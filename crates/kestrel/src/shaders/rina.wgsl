struct Rina {
    output: vec2<f32>,
    texel: vec2<f32>,
    destination: vec4<f32>,
    shade: vec4<f32>,
    slab: vec4<f32>,
    bridge: vec4<f32>,
    radius: f32,
    round: f32,
    frost: f32,
    scale: f32,
    lenses: u32,
    softness: f32,
    axis: vec2<f32>,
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

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let corner = vec2<f32>(f32(index & 1u), f32(index >> 1u));
    let point = rina.destination.xy + corner * rina.destination.zw;
    return vec4<f32>(point / rina.output * 2.0 - 1.0, 0.0, 1.0);
}

const EDGE_SIZE: f32 = 32.0;
const FALLOFF: f32 = 1.25;
const RIM_WIDTH: f32 = 4.8;
const RGB_FRINGING: f32 = 0.13;
const FRESNEL_WIDTH: f32 = 0.9;
const SPECULAR: f32 = 0.10;
const EDGE_SHADOW: f32 = 0.7;
const EDGE_GLOW: f32 = 0.5;
const SHADOW: f32 = 0.3;
const NOISE: f32 = 0.1;

struct Rim {
    shift: vec2<f32>,
    split: vec2<f32>,
    reflection: vec2<f32>,
    shade: f32,
    glow: f32,
    inward: vec2<f32>,
}

fn rim(p: vec2<f32>, half_size: vec2<f32>, radius: f32, edge: Outline, strength: f32, open: vec4<f32>) -> Rim {
    let limit = min(half_size.x, half_size.y);
    let d = max(0.0, -edge.distance);
    let size = min(EDGE_SIZE * rina.scale, limit);
    let circular = radius >= limit - 0.5 && abs(half_size.x - half_size.y) < 0.035 * limit;
    let reach = 0.35 * size * select(RIM_WIDTH, 1.0, circular);
    let band = min(reach, select(limit, radius, radius > 0.0));
    if d >= band || strength <= 0.0 {
        return Rim();
    }
    var normal = edge.normal;
    if radius <= 0.0 {
        let sides = max(abs(p) - half_size + band, vec2<f32>(0.0));
        normal = sign(p) * sides / max(length(sides), 0.001);
    }
    normal *= select(open.xy, open.zw, p > vec2<f32>(0.0));
    let weight = strength * dot(normal, normal);
    if weight <= 0.0 {
        return Rim();
    }
    let depth = clamp(1.0 - d / max(1.0, 0.55 * FALLOFF * size), 0.0, 1.0);
    let curvature = pow(1.0 - sqrt(1.0 - depth * depth), 0.7);
    let inward = -normal * band;
    let bend = curvature * (1.0 - d / band) * strength * 1.4;
    let shift = inward * bend;
    let split = shift * (0.9 * RGB_FRINGING * curvature);
    let glow = 1.0 - smoothstep(0.0, 0.6 * band, d);
    let straight = max(half_size - radius, vec2<f32>(0.0));
    let taper_size = max(radius, 4.0 * rina.scale);
    let lead = min(0.6 * taper_size, straight.x);
    let tail = min(taper_size, straight.y);
    let side = straight - abs(p);
    let turn = (1.0 + abs(normal.x) - abs(normal.y)) * 0.78539816;
    let arc = radius * turn + max(side.y, 0.0) - max(side.x, 0.0);
    let taper = 1.0 - smoothstep(-lead, 1.5707963 * radius + tail + 0.001, arc);
    let span = clamp(band * 0.24 * FRESNEL_WIDTH, 1.0, 2.5 * FRESNEL_WIDTH) * taper;
    let crest = max(0.0, 1.0 - d / max(span, 0.001)) * sqrt(taper);
    let bloom = exp(-d / max(1.5, band * 0.25)) * taper * taper;
    let light = select(1.0, 0.6, normal.y > 0.0);
    let reflection = vec2<f32>(crest / (2.35 - 1.35 * crest), light * SPECULAR * (crest + 0.35 * bloom));
    let border = step(0.5, abs(normal.x)) * smoothstep(tail - 45.0 * rina.scale, tail + 8.0 * rina.scale, side.y);
    let line = clamp(0.02 * band, 0.5 * rina.scale, rina.scale) * border;
    let shadow = border * (1.0 - smoothstep(line - 0.5, line + 0.5, d));
    return Rim(shift, split, reflection * weight, shadow * weight, glow * glow * weight, inward);
}

fn control_rim(position: vec2<f32>) -> Rim {
    for (var index = 0u; index < rina.lenses; index++) {
        let clip = lenses[index].clip;
        if any(position < clip.xy) || any(position > clip.zw) {
            continue;
        }
        let lens = lenses[index];
        let p = position - lens.middle;
        let edge = outline(p, lens.half_size, lens.radius, lens.round);
        let coverage = clamp(0.5 - edge.distance, 0.0, 1.0);
        if coverage > 0.0 {
            return rim(p, lens.half_size, lens.radius, edge, coverage * lens.strength, vec4<f32>(1.0));
        }
    }
    return Rim();
}

fn bounded(position: vec2<f32>) -> vec2<f32> {
    let inside = clamp(position, rina.slab.xy + 0.5, rina.slab.xy + rina.slab.zw - 0.5);
    return inside / rina.output;
}

fn sharp(position: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(backdrop, backdrop_sampler, bounded(position), 0.0);
}

fn dispersed(at: vec2<f32>, split: vec2<f32>) -> vec4<f32> {
    if dot(split, split) > 0.04 {
        let center = sharp(at);
        let third = split / 3.0;
        let warm = sharp(at + third).rgb;
        let cool = sharp(at - third).rgb;
        let warmer = sharp(at + 2.0 * third).rgb;
        let cooler = sharp(at - 2.0 * third).rgb;
        let red = (warm.r + 2.0 * warmer.r + 3.0 * sharp(at + split).r) / 6.0;
        let blue = (cool.b + 2.0 * cooler.b + 3.0 * sharp(at - split).b) / 6.0;
        let green = (3.0 * center.g + 2.0 * (warm.g + cool.g) + warmer.g + cooler.g) / 9.0;
        return vec4<f32>(red, green, blue, center.a);
    }
    if rina.softness == 0.0 {
        return sharp(at);
    }
    let diagonal = vec2<f32>(rina.softness);
    let opposite = vec2<f32>(rina.softness, -rina.softness);
    return 0.25 * (sharp(at + diagonal) + sharp(at - diagonal) + sharp(at + opposite) + sharp(at - opposite));
}

fn transmitted(at: vec2<f32>, split: vec2<f32>) -> vec4<f32> {
    var color = vec4<f32>(0.0);
    if rina.frost < 1.0 {
        color = dispersed(at, split);
    }
    if rina.frost > 0.0 {
        let blurred = kawase_up(frosted, backdrop_sampler, bounded(at), rina.texel);
        color = mix(color, blurred, rina.frost);
    }
    return color;
}

fn illuminate(base: vec3<f32>, position: vec2<f32>, pane: Rim, lens: Rim) -> vec3<f32> {
    let brightness = dot(base, LUMA);
    let shade = max(pane.shade, lens.shade) * EDGE_SHADOW * (0.5 + 0.5 * brightness);
    var body = base * (1.0 - shade);
    let glow = max(pane.glow, lens.glow) * (1.0 - rina.frost);
    if glow > 0.01 {
        let dir = select(pane.inward, lens.inward, lens.glow > pane.glow);
        let stride = dir * 0.6;
        let bounce = (sharp(position + stride).rgb + sharp(position + 2.0 * stride).rgb + sharp(position + 3.0 * stride).rgb) / 3.0;
        let low = min(bounce.r, min(bounce.g, bounce.b));
        let high = max(bounce.r, max(bounce.g, bounce.b));
        let chroma = high - low;
        let vivid = (bounce - low) * (high / max(0.001, chroma));
        body = mix(body, min(vivid * 1.15, vec3<f32>(1.0)), glow * smoothstep(0.06, 0.4, chroma) * 0.85 * EDGE_GLOW);
    }
    let reflection = max(pane.reflection, lens.reflection);
    let intensity = min(0.35, reflection.x * (0.32 + 0.68 * dot(body, LUMA)));
    let shadow = 1.0 - 0.2 * SHADOW * smoothstep(0.25, 1.0, (position.y - rina.slab.y) / rina.slab.w);
    let lit = mix(body, vec3<f32>(1.0), intensity) * shadow;
    return mix(lit, vec3<f32>(1.0), reflection.y);
}

fn melt(a: Outline, b: Outline, softness: f32) -> Outline {
    let h = clamp(0.5 + 0.5 * (b.distance - a.distance) / softness, 0.0, 1.0);
    let distance = mix(b.distance, a.distance, h) - softness * h * (1.0 - h);
    return Outline(distance, mix(b.normal, a.normal, h));
}

fn bulb(p: vec2<f32>, radius: f32) -> Outline {
    let d = length(p);
    return Outline(d - radius, p / max(d, 0.001));
}

struct GlassEdge {
    shape: Outline,
    local: vec2<f32>,
    half_size: vec2<f32>,
    radius: f32,
    bead: f32,
    curve: f32,
}

fn returning(plain: GlassEdge, tangent: vec2<f32>, x: f32, y: f32) -> GlassEdge {
    let axis = rina.axis;
    let width = rina.bridge.y;
    let depth = rina.bridge.z;
    let tip = depth * 1.25 * (1.0 - smoothstep(0.4, 0.9, -rina.bridge.w));
    let radius = min(width * 0.44, tip * 0.58);
    let center = tip - radius;
    let shaft = tangent * x + axis * (y - clamp(y, 0.0, center));
    let local = tangent * x + axis * (y - center);
    let joint = max(0.01, radius * 0.74);
    let drop = melt(bulb(shaft, radius * 0.73), bulb(local, radius), joint);
    let base = melt(drop, Outline(depth - y, -axis), joint);
    var shape = melt(plain.shape, base, joint);
    shape.normal /= max(length(shape.normal), 0.001);
    let body = smoothstep(-joint, joint, y) * (1.0 - smoothstep(0.75 * width, width, abs(x)));
    let span = max(1.0, radius);
    return GlassEdge(shape, mix(plain.local, local, body), mix(plain.half_size, vec2<f32>(span), body),
        mix(plain.radius, span * 0.95, body), 0.0, body);
}

fn glass_edge(position: vec2<f32>) -> GlassEdge {
    let axis = rina.axis;
    let depth = rina.bridge.z;
    let half_size = (rina.slab.zw - abs(axis) * depth) * 0.5;
    let origin = rina.slab.xy + max(-axis, vec2<f32>(0.0)) * depth;
    let p = position - origin - half_size;
    let edge = outline(p, half_size, rina.radius, rina.round);
    let plain = GlassEdge(edge, p, half_size, rina.radius, 0.0, 0.0);
    if depth == 0.0 {
        return plain;
    }
    let tangent = abs(axis.yx);
    let width = rina.bridge.y;
    let progress = rina.bridge.w;
    let x = dot(position, tangent) - rina.bridge.x;
    let y = dot(p, axis) - dot(half_size, abs(axis));
    if abs(x) > width || y < -width {
        return plain;
    }
    if progress < 0.0 {
        return returning(plain, tangent, x, y);
    }
    let size = width * 0.5 * (1.0 - smoothstep(0.32, 0.72, progress));
    let softness = max(rina.scale, size);
    let retreat = width * 0.2 * smoothstep(0.63, 0.78, progress);
    let head = bulb(tangent * x + axis * (y - size * 0.32), size - retreat);
    let foot = bulb(tangent * x + axis * (y - depth + size * 0.14), size * 0.77 - retreat);
    let neck = melt(head, foot, softness);
    let fall = smoothstep(0.54, 0.9, progress);
    let center = depth * (0.45 + fall * fall * 0.825);
    let stretch = 1.0 + fall * (0.6 - 0.9 * fall);
    let radius = min(width * 0.21, depth * 0.21);
    let local = tangent * x * stretch + axis * (y - center) / stretch;
    var bead = bulb(local, radius);
    bead.normal *= tangent * stretch + abs(axis) / stretch;
    let drop = melt(neck, bead, max(width * 0.22, softness));
    let join = max(softness * 0.8, width * 0.16);
    let anchor = Outline(depth - y, -axis);
    let base = melt(drop, anchor, join);
    var shape = melt(edge, base, join);
    shape.normal /= max(length(shape.normal), 0.001);
    let body = smoothstep(-join, join, y) * (1.0 - smoothstep(0.75 * width, width, abs(x)));
    let separation = smoothstep(0.48, 0.65, progress);
    let lens = separation * (1.0 - smoothstep(0.0, join, bead.distance));
    let span = mix(max(size, radius), radius, separation);
    return GlassEdge(shape, mix(p, local, body), mix(half_size, vec2<f32>(span), body),
        mix(rina.radius, span * 0.95, body), lens, body);
}

@fragment
fn fs_main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let glass = glass_edge(position.xy);
    let coverage = clamp(0.5 - glass.shape.distance, 0.0, 1.0);
    if coverage == 0.0 {
        return vec4<f32>(0.0);
    }
    let margins = vec4<f32>(rina.slab.xy, rina.output - rina.slab.xy - rina.slab.zw);
    let open = select(vec4<f32>(0.0), vec4<f32>(1.0), margins > vec4<f32>(0.0));
    var pane = rim(glass.local, glass.half_size, glass.radius, glass.shape, 1.0, open);
    if glass.curve > 0.0 {
        let distance = max(-glass.shape.distance, 0.0);
        let fresnel = 1.0 - smoothstep(0.0, 1.8 * rina.scale, distance);
        let shine = 0.5 + 0.5 * dot(glass.shape.normal, vec2<f32>(-0.8, -0.6));
        let reflection = glass.curve * fresnel * (0.14 + 0.23 * shine);
        pane.reflection.y = max(pane.reflection.y, reflection);
        pane.shade *= 1.0 - glass.curve;
    }
    if glass.bead > 0.0 {
        let normal = glass.local / max(glass.radius, 0.001);
        let sheen = length(normal + vec2<f32>(0.35, 0.46));
        pane.reflection.y += 0.48 * glass.bead * (1.0 - smoothstep(0.04, 0.35, sheen));
    }
    let lens = control_rim(position.xy);
    let sample = transmitted(position.xy + pane.shift + lens.shift, pane.split + lens.split);
    let color = shaded(sample, rina.shade.x, rina.shade.y, rina.shade.z);
    let lit = illuminate(color.rgb / max(color.a, 0.001), position.xy, pane, lens);
    let grain = fract(52.982 * fract(dot(position.xy, vec2<f32>(0.06711056, 0.00583715))));
    let finish = mix(lit, vec3<f32>(0.4), NOISE * grain);
    return vec4<f32>(finish, 1.0) * (color.a * rina.shade.w * coverage);
}
