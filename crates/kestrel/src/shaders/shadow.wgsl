struct Shadow {
    output: vec2<f32>,
    blur: f32,
    alpha: f32,
    destination: vec4<f32>,
    shape: vec4<f32>,
    hole: vec4<f32>,
    radius: f32,
}

var<immediate> shadow: Shadow;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let corner = vec2<f32>(f32(index & 1u), f32(index >> 1u));
    let point = shadow.destination.xy + corner * shadow.destination.zw;
    return vec4<f32>(point / shadow.output * 2.0 - 1.0, 0.0, 1.0);
}

fn erf(x: f32) -> f32 {
    let a = abs(x);
    let t = 1.0 / (1.0 + 0.3275911 * a);
    let poly = ((((1.061405429 * t - 1.453152027) * t + 1.421413741) * t - 0.284496736) * t + 0.254829592) * t;
    return sign(x) * (1.0 - poly * exp(-a * a));
}

@fragment
fn fs_main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let outside = 1.0 - shape_coverage(position.xy, shadow.hole, shadow.radius, 0.0);
    if outside == 0.0 {
        discard;
    }
    let sigma = max(shadow.blur * 0.5, 0.5);
    let distance = shape_distance(position.xy, shadow.shape, shadow.radius, 0.0);
    let falloff = 0.5 - 0.5 * erf(distance / (sigma * 1.4142135));
    return vec4<f32>(0.0, 0.0, 0.0, shadow.alpha * falloff * outside);
}
