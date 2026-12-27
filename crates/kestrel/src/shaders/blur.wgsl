struct Pass {
    output: vec2<f32>,
    texel: vec2<f32>,
    destination: vec4<f32>,
    color: vec4<f32>,
    shape: vec4<f32>,
    radius: f32,
    round: f32,
    blend: vec2<f32>,
    shade: f32,
    scale: f32,
    axis: vec2<f32>,
    bridge: vec4<f32>,
    wallpaper_shift: f32,
    tip: f32,
    wallpaper_stretch: f32,
}

var<immediate> pass_: Pass;

@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var source_sampler: sampler;
@group(0) @binding(2) var blue_noise: texture_2d<f32>;

struct PassOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> PassOut {
    let corner = vec2<f32>(f32(index & 1u), f32(index >> 1u));
    let point = pass_.destination.xy + corner * pass_.destination.zw;
    var out: PassOut;
    out.position = vec4<f32>(point / pass_.output * 2.0 - 1.0, 0.0, 1.0);
    out.uv = point / pass_.output;
    return out;
}

fn tap(uv: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(source, source_sampler, uv, 0.0);
}

@fragment
fn fs_down(in: PassOut) -> @location(0) vec4<f32> {
    let t = pass_.texel;
    var sum = tap(in.uv) * 4.0;
    sum += tap(in.uv - t);
    sum += tap(in.uv + t);
    sum += tap(in.uv + vec2<f32>(t.x, -t.y));
    sum += tap(in.uv + vec2<f32>(-t.x, t.y));
    return sum / 8.0;
}

fn upsample(uv: vec2<f32>) -> vec4<f32> {
    var at = uv;
    if pass_.wallpaper_shift != 0.0 {
        at.x = fract(at.x - pass_.wallpaper_shift);
    }
    return kawase_up(source, source_sampler, unstretched(at, pass_.wallpaper_stretch), pass_.texel);
}

@fragment
fn fs_up(in: PassOut) -> @location(0) vec4<f32> {
    return upsample(in.uv) * shape_coverage(in.position.xy, pass_.shape, pass_.radius, pass_.round);
}

fn finish_glass(position: vec2<f32>, color: vec4<f32>) -> vec4<f32> {
    if pass_.bridge.z == 0.0 {
        return color * shape_coverage(position, pass_.shape, pass_.radius, pass_.round);
    }
    let edge = glass_edge(position, pass_.shape, pass_.radius, pass_.round, pass_.bridge, pass_.axis, pass_.scale, pass_.tip);
    let coverage = clamp(0.5 - edge.shape.distance, 0.0, 1.0);
    if edge.curve == 0.0 && edge.shape.distance < -pass_.scale {
        return color;
    }
    if edge.curve == 0.0 {
        let border = 1.0 - smoothstep(0.44, 0.88, abs(pass_.bridge.w));
        let rim = 0.1 * border * smoothstep(-pass_.scale, 0.0, edge.shape.distance);
        return vec4<f32>(mix(color.rgb, vec3<f32>(color.a), rim), color.a) * coverage;
    }
    if coverage == 0.0 {
        return vec4<f32>(0.0);
    }
    let light = 0.5 + 0.5 * dot(edge.shape.normal, vec2<f32>(-0.8, -0.6));
    let rim = 1.0 - smoothstep(0.0, 1.6 * pass_.scale, -edge.shape.distance);
    let sheen = length(edge.local / max(edge.radius, 0.001) + vec2<f32>(0.35, 0.46));
    let glint = edge.bead * (1.0 - smoothstep(0.04, 0.35, sheen));
    let reflection = edge.curve * (rim * (0.10 + 0.24 * light) + 0.44 * glint);
    return vec4<f32>(mix(color.rgb, vec3<f32>(color.a), reflection), color.a) * coverage;
}

@fragment
fn fs_glass(in: PassOut) -> @location(0) vec4<f32> {
    let blurred = upsample(in.uv);
    if any(pass_.blend != vec2<f32>(0.0)) {
        let t = dot(in.position.xy - pass_.color.xy, pass_.blend) + pass_.color.z;
        return finish_glass(in.position.xy, blurred * (0.8 * smoothstep(0.0, 1.0, t) * pass_.color.w));
    }
    let color = shaded(blurred, pass_.color.x, pass_.color.y, pass_.color.z);
    let rgb = grain(color.rgb / max(color.a, 0.001), in.position.xy);
    return finish_glass(in.position.xy, vec4<f32>(rgb * color.a, color.a) * pass_.color.w);
}

@fragment
fn fs_outline(in: PassOut) -> @location(0) vec4<f32> {
    let glass = shaded(upsample(in.uv), pass_.color.x, pass_.color.y, pass_.color.z);
    let outlined = min(glass.rgb * pass_.shade, vec3<f32>(glass.a));
    return vec4<f32>(outlined, glass.a) * pass_.color.w;
}

const BLEND_LUMA: vec3<f32> = vec3<f32>(0.3, 0.59, 0.11);
const GRAIN: f32 = 0.005;

fn with_luminosity(color: vec3<f32>, goal: f32) -> vec3<f32> {
    let moved = color + goal - dot(color, BLEND_LUMA);
    let low = min(min(moved.r, moved.g), moved.b);
    let high = max(max(moved.r, moved.g), moved.b);
    var kept = moved;
    if low < 0.0 {
        kept = goal + (kept - goal) * goal / (goal - low);
    }
    if high > 1.0 {
        kept = goal + (kept - goal) * (1.0 - goal) / (high - goal);
    }
    return kept;
}

fn grain(color: vec3<f32>, position: vec2<f32>) -> vec3<f32> {
    let cell = vec2<i32>(position) & vec2<i32>(63);
    let other = (cell + vec2<i32>(32, 21)) & vec2<i32>(63);
    let dither = textureLoad(blue_noise, cell, 0).r + textureLoad(blue_noise, other, 0).r - 1.0;
    let strength = GRAIN * mix(0.5, 1.0, dot(color, LUMA));
    return clamp(color + dither * strength, vec3<f32>(0.0), vec3<f32>(1.0));
}

@fragment
fn fs_maris(in: PassOut) -> @location(0) vec4<f32> {
    let blurred = upsample(in.uv);
    let tint = pass_.color.rgb;
    var color = blurred.rgb / max(blurred.a, 0.001);
    color = mix(color, with_luminosity(color, dot(tint, BLEND_LUMA)), pass_.blend.x);
    color = mix(color, with_luminosity(tint, dot(color, BLEND_LUMA)), pass_.blend.y);
    color = grain(color, in.position.xy);
    return finish_glass(in.position.xy, vec4<f32>(color * blurred.a, blurred.a) * pass_.color.w);
}

@fragment
fn fs_tint(in: PassOut) -> @location(0) vec4<f32> {
    return finish_glass(in.position.xy, vec4<f32>(pass_.color.rgb, 1.0) * pass_.color.w);
}
