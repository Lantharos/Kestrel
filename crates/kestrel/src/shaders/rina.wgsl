struct Rina {
    output: vec2<f32>,
    texel: vec2<f32>,
    destination: vec4<f32>,
    shade: vec4<f32>,
    slab: vec4<f32>,
    open: vec4<f32>,
    radius: f32,
    round: f32,
    frost: f32,
    scale: f32,
    lenses: u32,
}

struct Lens {
    middle: vec2<f32>,
    half_size: vec2<f32>,
    clip: vec4<f32>,
    radius: f32,
    round: f32,
    strength: f32,
}

var<immediate> rina: Rina;

@group(0) @binding(0) var backdrop: texture_2d<f32>;
@group(0) @binding(1) var backdrop_sampler: sampler;
@group(0) @binding(2) var frosted: texture_2d<f32>;
@group(0) @binding(3) var<uniform> lenses: array<Lens, 16>;

const BEVEL_MAX: f32 = 36.0;
const LENS_BEVEL_MAX: f32 = 28.0;
const PULL: f32 = 0.65;
const EASE: f32 = 2.0;
const DEPTH: f32 = 1.0 + PULL * EASE;
const WIDEST_FRINGE: f32 = 1.0;
const SPLIT: f32 = 0.2;
const FRINGE_SHARE: f32 = 0.6;
const CLOSED: f32 = 10000.0;
const LIGHT: vec2<f32> = vec2<f32>(-0.7071, -0.7071);
const ECHO: f32 = 0.6;
const FOCUS: f32 = 6.0;
const LINE: f32 = 1.2;
const GLOW: f32 = 0.35;
const SHINE: f32 = 0.75;

struct Edge {
    lens: vec3<f32>,
    bevel: f32,
    inside: f32,
    strength: f32,
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let corner = vec2<f32>(f32(index & 1u), f32(index >> 1u));
    let point = rina.destination.xy + corner * rina.destination.zw;
    return vec4<f32>(point / rina.output * 2.0 - 1.0, 0.0, 1.0);
}

fn bevel_toward(p: vec2<f32>, half_size: vec2<f32>, radius: f32, bevel: f32) -> vec3<f32> {
    let core = max(half_size - vec2<f32>(bevel), vec2<f32>(0.0));
    let delta = max(abs(p) - core, vec2<f32>(0.0));
    let reach = length(delta);
    if reach < 0.001 {
        return vec3<f32>(bevel, 0.0, 0.0);
    }
    let ray = delta / reach;
    let side_hits = (half_size - core) / max(ray, vec2<f32>(0.0001));
    var hit = min(side_hits.x, side_hits.y);
    let arc_center = half_size - vec2<f32>(radius);
    let point = core + ray * hit;
    if point.x > arc_center.x && point.y > arc_center.y {
        let from_arc = core - arc_center;
        let b = dot(from_arc, ray);
        hit = -b + sqrt(max(b * b - dot(from_arc, from_arc) + radius * radius, 0.0));
    }
    return vec3<f32>(max(hit - reach, 0.0), sign(p) * ray);
}

fn edge_at(position: vec2<f32>) -> Edge {
    let grown = (vec4<f32>(1.0) - rina.open) * CLOSED;
    let rect = vec4<f32>(rina.slab.xy - grown.xy, rina.slab.zw + grown.xy + grown.zw);
    let half_size = rect.zw * 0.5;
    let p = position - rect.xy - half_size;
    let narrow = min(rina.slab.z, rina.slab.w);
    let radius = min(rina.radius, narrow * 0.5);
    let bevel = min(narrow * 0.5 / DEPTH, BEVEL_MAX * rina.scale);
    var edge: Edge;
    let bend = min(max(radius, bevel * DEPTH), narrow * 0.5);
    edge.lens = bevel_toward(p, half_size, bend, bevel * DEPTH);
    edge.bevel = bevel;
    edge.inside = max(-shape_distance(position, rect, radius, rina.round), 0.0);
    edge.strength = 1.0;
    return edge;
}

fn lens_at(position: vec2<f32>) -> Edge {
    var edge: Edge;
    edge.lens = vec3<f32>(1.0, 0.0, 0.0);
    edge.bevel = 1.0;
    edge.inside = 1.0;
    edge.strength = 0.0;
    for (var index = 0u; index < rina.lenses; index++) {
        let lens = lenses[index];
        let p = position - lens.middle;
        let outside = abs(p) - lens.half_size;
        if max(outside.x, outside.y) >= 1.0 || any(position < lens.clip.xy) || any(position > lens.clip.zw) {
            continue;
        }
        let narrow = min(lens.half_size.x, lens.half_size.y);
        let radius = min(lens.radius, narrow);
        let distance = shape_distance(position, vec4<f32>(lens.middle - lens.half_size, lens.half_size * 2.0), radius, lens.round);
        let covered = clamp(0.5 - distance, 0.0, 1.0);
        if covered <= 0.0 {
            continue;
        }
        edge.bevel = min(narrow / DEPTH, LENS_BEVEL_MAX * rina.scale);
        edge.lens = bevel_toward(p, lens.half_size, radius, edge.bevel * DEPTH);
        edge.inside = max(-distance, 0.0);
        edge.strength = lens.strength * covered;
        break;
    }
    return edge;
}

fn pull(edge: Edge) -> vec2<f32> {
    let x = edge.lens.x / edge.bevel;
    var rise = 1.0 - smoothstep(1.0, DEPTH, x);
    if x < 1.0 {
        rise = 1.0 - (1.0 - x) * (1.0 - x);
    }
    return -edge.lens.yz * edge.bevel * PULL * rise * edge.strength;
}

fn fringe(edge: Edge) -> vec2<f32> {
    let rim = max(1.0 - edge.lens.x / edge.bevel, 0.0);
    return edge.lens.yz * WIDEST_FRINGE * rina.scale * rim * rim * edge.strength;
}

fn sharp(position: vec2<f32>) -> vec4<f32> {
    let inside = clamp(position, rina.slab.xy + 0.5, rina.slab.xy + rina.slab.zw - 0.5);
    return textureSampleLevel(backdrop, backdrop_sampler, inside / rina.output, 0.0);
}

fn refracted(position: vec2<f32>, edge: Edge, lens: Edge) -> vec4<f32> {
    let at = position + pull(edge) + pull(lens);
    var color = sharp(at);
    let split = fringe(edge) + fringe(lens);
    if length(split) >= SPLIT {
        let apart = vec2<f32>(sharp(at - split).r, sharp(at + split).b);
        let fringed = mix(color.rb, apart, FRINGE_SHARE);
        color = vec4<f32>(fringed.x, color.g, fringed.y, color.a);
    }
    if rina.frost > 0.0 {
        let blurred = kawase_up(frosted, backdrop_sampler, at / rina.output, rina.texel);
        color = mix(color, blurred, rina.frost);
    }
    return color;
}

fn glint(color: vec3<f32>, edge: Edge) -> vec3<f32> {
    let normal = edge.lens.yz;
    let toward = max(dot(normal, LIGHT), 0.0);
    let away = ECHO * max(dot(normal, -LIGHT), 0.0);
    let facing = pow(max(toward, away), FOCUS);
    let line = clamp(1.0 - edge.inside / max(LINE * rina.scale, 1.0), 0.0, 1.0);
    let glow = pow(clamp(1.0 - edge.lens.x / edge.bevel, 0.0, 1.0), 3.0) * GLOW;
    return mix(color, vec3<f32>(1.0), SHINE * edge.strength * facing * max(line, glow));
}

fn lit(color: vec3<f32>, edge: Edge, lens: Edge) -> vec3<f32> {
    var glinted = color;
    if all(rina.open == vec4<f32>(1.0)) {
        glinted = glint(glinted, edge);
    }
    if lens.strength > 0.0 {
        glinted = glint(glinted, lens);
    }
    return glinted;
}

@fragment
fn fs_main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let edge = edge_at(position.xy);
    let lens = lens_at(position.xy);
    let color = shaded(refracted(position.xy, edge, lens), rina.shade.x, rina.shade.y, rina.shade.z);
    let alpha = max(color.a, 0.001);
    let glinted = vec4<f32>(lit(color.rgb / alpha, edge, lens) * color.a, color.a);
    return glinted * rina.shade.w * shape_coverage(position.xy, rina.slab, rina.radius, rina.round);
}
