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

fn round_distance(p: vec2<f32>, half_size: vec2<f32>, radius: f32) -> f32 {
    let circle = min(radius, min(half_size.x, half_size.y));
    let q = abs(p) - half_size + circle;
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - circle;
}

fn shape_distance(point: vec2<f32>, rect: vec4<f32>, radius: f32, round: f32) -> f32 {
    let half_size = rect.zw * 0.5;
    let p = point - rect.xy - half_size;
    if round == 1.0 {
        return round_distance(p, half_size, radius);
    }
    if round >= 2.0 {
        let mask = u32(round - 2.0);
        let bit = select(select(1u, 2u, p.x >= 0.0), select(8u, 4u, p.x >= 0.0), p.y >= 0.0);
        if (mask & bit) == 0u {
            let edge = abs(p) - half_size;
            return max(edge.x, edge.y);
        }
    }
    return squircle_distance(p, half_size, radius);
}

fn shape_coverage(point: vec2<f32>, rect: vec4<f32>, radius: f32, round: f32) -> f32 {
    if radius < 0.0 {
        return 1.0;
    }
    return clamp(0.5 - shape_distance(point, rect, radius, round), 0.0, 1.0);
}
