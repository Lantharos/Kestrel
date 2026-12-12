const CORNER_REACH: f32 = 1.8666667;
const CORNER_CUT: f32 = 0.29289322;

fn squircle_distance(p: vec2<f32>, half_size: vec2<f32>, radius: f32) -> f32 {
    let limit = min(half_size.x, half_size.y);
    let reach = min(radius * CORNER_REACH, limit);
    let q = abs(p) - half_size + reach;
    if reach <= 0.0 || q.x <= 0.0 || q.y <= 0.0 {
        let edge = q - reach;
        return max(edge.x, edge.y);
    }
    let circle = min(radius, limit);
    let n = log(0.5) / log(1.0 - CORNER_CUT * circle / reach);
    let o = q / reach;
    let l = pow(pow(o.x, n) + pow(o.y, n), 1.0 / n);
    let slope = pow(o / l, vec2<f32>(n - 1.0));
    return (l - 1.0) * reach / length(slope);
}

fn shape_distance(point: vec2<f32>, rect: vec4<f32>, radius: f32) -> f32 {
    let half_size = rect.zw * 0.5;
    return squircle_distance(point - rect.xy - half_size, half_size, radius);
}

fn shape_coverage(point: vec2<f32>, rect: vec4<f32>, radius: f32) -> f32 {
    if radius < 0.0 {
        return 1.0;
    }
    return clamp(0.5 - shape_distance(point, rect, radius), 0.0, 1.0);
}
