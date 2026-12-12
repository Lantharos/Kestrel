struct Pass {
    output: vec2<f32>,
    texel: vec2<f32>,
    destination: vec4<f32>,
    color: vec4<f32>,
    shape: vec4<f32>,
    radius: f32,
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

@fragment
fn fs_up(in: PassOut) -> @location(0) vec4<f32> {
    let t = pass_.texel;
    var sum = tap(in.uv + vec2<f32>(-t.x * 2.0, 0.0));
    sum += tap(in.uv + vec2<f32>(-t.x, t.y)) * 2.0;
    sum += tap(in.uv + vec2<f32>(0.0, t.y * 2.0));
    sum += tap(in.uv + vec2<f32>(t.x, t.y)) * 2.0;
    sum += tap(in.uv + vec2<f32>(t.x * 2.0, 0.0));
    sum += tap(in.uv + vec2<f32>(t.x, -t.y)) * 2.0;
    sum += tap(in.uv + vec2<f32>(0.0, -t.y * 2.0));
    sum += tap(in.uv + vec2<f32>(-t.x, -t.y)) * 2.0;
    return sum / 12.0 * shape_coverage(in.position.xy, pass_.shape, pass_.radius);
}

@fragment
fn fs_solid(in: PassOut) -> @location(0) vec4<f32> {
    return pass_.color * shape_coverage(in.position.xy, pass_.shape, pass_.radius);
}
