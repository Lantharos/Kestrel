struct Pass {
    output: vec2<f32>,
    texel: vec2<f32>,
    destination: vec4<f32>,
    color: vec4<f32>,
    shape: vec4<f32>,
    radius: f32,
    round: f32,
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

const LUMA: vec3<f32> = vec3<f32>(0.2126, 0.7152, 0.0722);

fn upsample(uv: vec2<f32>) -> vec4<f32> {
    let t = pass_.texel;
    var sum = tap(uv + vec2<f32>(-t.x * 2.0, 0.0));
    sum += tap(uv + vec2<f32>(-t.x, t.y)) * 2.0;
    sum += tap(uv + vec2<f32>(0.0, t.y * 2.0));
    sum += tap(uv + vec2<f32>(t.x, t.y)) * 2.0;
    sum += tap(uv + vec2<f32>(t.x * 2.0, 0.0));
    sum += tap(uv + vec2<f32>(t.x, -t.y)) * 2.0;
    sum += tap(uv + vec2<f32>(0.0, -t.y * 2.0));
    sum += tap(uv + vec2<f32>(-t.x, -t.y)) * 2.0;
    return sum / 12.0;
}

@fragment
fn fs_up(in: PassOut) -> @location(0) vec4<f32> {
    return upsample(in.uv) * shape_coverage(in.position.xy, pass_.shape, pass_.radius, pass_.round);
}

fn shaded_glass(uv: vec2<f32>) -> vec4<f32> {
    let color = upsample(uv);
    let dim = pass_.color.x;
    let lift = pass_.color.y;
    let saturation = pass_.color.z;
    let luma = dot(color.rgb, LUMA) / max(color.a, 0.001);
    let dimmed = color.rgb * (1.0 - dim * smoothstep(0.3, 0.95, luma));
    let lifted = mix(dimmed, vec3<f32>(color.a), lift * (1.0 - smoothstep(0.1, 0.9, luma)));
    let grey = vec3<f32>(dot(lifted, LUMA));
    let shaded = clamp(mix(grey, lifted, saturation), vec3<f32>(0.0), vec3<f32>(color.a));
    return vec4<f32>(shaded, color.a);
}

@fragment
fn fs_glass(in: PassOut) -> @location(0) vec4<f32> {
    return shaded_glass(in.uv) * pass_.color.w * shape_coverage(in.position.xy, pass_.shape, pass_.radius, pass_.round);
}

@fragment
fn fs_outline(in: PassOut) -> @location(0) vec4<f32> {
    let glass = shaded_glass(in.uv);
    let outlined = min(glass.rgb * pass_.shade, vec3<f32>(glass.a));
    return vec4<f32>(outlined, glass.a) * pass_.color.w;
}

@fragment
fn fs_solid(in: PassOut) -> @location(0) vec4<f32> {
    return pass_.color * shape_coverage(in.position.xy, pass_.shape, pass_.radius, pass_.round);
}
