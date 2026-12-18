const CORNER_REACH: f32 = 1.8666667;
const CORNER_CUT: f32 = 0.29289322;
const SQUIRCLE_N: f32 = 4.0611372;
const SQUIRCLE_INV_N: f32 = 0.24623645;

struct Outline {
    distance: f32,
    normal: vec2<f32>,
}

fn outline(p: vec2<f32>, half_size: vec2<f32>, radius: f32, round: f32) -> Outline {
    let extent = abs(p) - half_size;
    let limit = min(half_size.x, half_size.y);
    let circle = min(radius, limit);
    let reach = select(min(radius * CORNER_REACH, limit), circle, round == 1.0);
    let q = extent + reach;
    let side = select(vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), extent.x > extent.y);
    let flat = Outline(max(extent.x, extent.y), side * sign(p));
    if reach <= 0.0 || min(q.x, q.y) <= 0.0 {
        return flat;
    }
    if round == 1.0 {
        let r = length(q);
        return Outline(r - circle, sign(p) * q / r);
    }
    if round >= 2.0 {
        let mask = u32(round - 2.0);
        let bit = select(select(1u, 2u, p.x >= 0.0), select(8u, 4u, p.x >= 0.0), p.y >= 0.0);
        if (mask & bit) == 0u {
            return flat;
        }
    }
    let clamped = radius * CORNER_REACH > limit;
    let n = select(SQUIRCLE_N, log(0.5) / log(1.0 - CORNER_CUT * circle / reach), clamped);
    let inv_n = select(SQUIRCLE_INV_N, 1.0 / n, clamped);
    let o = q / reach;
    let l = pow(pow(o.x, n) + pow(o.y, n), inv_n);
    let slope = pow(o / l, vec2<f32>(n - 1.0));
    let magnitude = length(slope);
    return Outline((l - 1.0) * reach / magnitude, sign(p) * slope / magnitude);
}

fn shape_distance(point: vec2<f32>, rect: vec4<f32>, radius: f32, round: f32) -> f32 {
    let half_size = rect.zw * 0.5;
    return outline(point - rect.xy - half_size, half_size, radius, round).distance;
}

fn shape_coverage(point: vec2<f32>, rect: vec4<f32>, radius: f32, round: f32) -> f32 {
    if radius < 0.0 {
        return 1.0;
    }
    return clamp(0.5 - shape_distance(point, rect, radius, round), 0.0, 1.0);
}
