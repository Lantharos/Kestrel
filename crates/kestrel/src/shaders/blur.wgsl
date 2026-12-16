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
}

var<immediate> pass_: Pass;

@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var source_sampler: sampler;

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
    return kawase_up(source, source_sampler, uv, pass_.texel);
}

@fragment
fn fs_up(in: PassOut) -> @location(0) vec4<f32> {
    return upsample(in.uv) * shape_coverage(in.position.xy, pass_.shape, pass_.radius, pass_.round);
}

@fragment
fn fs_glass(in: PassOut) -> @location(0) vec4<f32> {
    let color = shaded(upsample(in.uv), pass_.color.x, pass_.color.y, pass_.color.z);
    return color * pass_.color.w * shape_coverage(in.position.xy, pass_.shape, pass_.radius, pass_.round);
}

@fragment
fn fs_outline(in: PassOut) -> @location(0) vec4<f32> {
    let glass = shaded(upsample(in.uv), pass_.color.x, pass_.color.y, pass_.color.z);
    let outlined = min(glass.rgb * pass_.shade, vec3<f32>(glass.a));
    return vec4<f32>(outlined, glass.a) * pass_.color.w;
}

const BLEND_LUMA: vec3<f32> = vec3<f32>(0.3, 0.59, 0.11);
const SPECKLE: f32 = 0.02;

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

fn noise(position: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(position, vec2<f32>(0.06711056, 0.00583715))));
}

@fragment
fn fs_maris(in: PassOut) -> @location(0) vec4<f32> {
    let blurred = upsample(in.uv);
    let tint = pass_.color.rgb;
    var color = blurred.rgb / max(blurred.a, 0.001);
    color = mix(color, with_luminosity(color, dot(tint, BLEND_LUMA)), pass_.blend.x);
    color = mix(color, with_luminosity(tint, dot(color, BLEND_LUMA)), pass_.blend.y);
    let grain = (noise(in.position.xy) + noise(in.position.xy + vec2<f32>(32.0, 21.0))) * 0.5;
    color = clamp(mix(color, vec3<f32>(grain), SPECKLE), vec3<f32>(0.0), vec3<f32>(1.0));
    let coverage = shape_coverage(in.position.xy, pass_.shape, pass_.radius, pass_.round);
    return vec4<f32>(color * blurred.a, blurred.a) * pass_.color.w * coverage;
}
