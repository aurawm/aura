// Draws one layer of a window. Everything is worked out on the undeformed
// window, in px from its top left corner, so borders and corners bend along
// with the sheet. All colours have premultiplied alpha.
//
// CONTENTS  the window itself: its pixels inside of a border, below its tabs
// FILL      the same with a plain colour in place of the pixels
// SHADOW    a soft shadow around, but not underneath, the window

#extension GL_OES_standard_derivatives : enable
precision highp float;

varying vec2 v_local;

uniform vec2 u_size;
uniform float u_radius;
uniform float u_border;
// The border is a gradient between these.
uniform vec4 u_color;
uniform vec4 u_color_end;
uniform vec4 u_fill;
uniform float u_alpha;

// Signed distance to the edge of a box with rounded corners.
float box(vec2 p, vec2 size, float radius) {
    vec2 q = abs(p - size * 0.5) - size * 0.5 + radius;
    return min(max(q.x, q.y), 0.0) + length(max(q, 0.0)) - radius;
}

// How much of a pixel is on the inside of an edge.
float coverage(float distance, float pixel) {
    return clamp(0.5 - distance / pixel, 0.0, 1.0);
}

#ifdef CONTENTS
uniform sampler2D u_texture;
uniform vec2 u_texture_size;
// The part of the texture that shows the window.
uniform vec2 u_contents;
uniform float u_supersample;
// The tabs. Only the lowest part of them shows, this high.
uniform sampler2D u_strip;
uniform vec2 u_strip_size;
uniform float u_head;

// A window that has not caught up with its new size yet, or refuses to, has
// nothing to show beyond its last pixel. Let that one fade out.
vec4 contents(vec2 p) {
    vec4 color;
    vec2 nearest;
    if (p.y < u_head) {
        p.y += u_strip_size.y - u_head;
        nearest = clamp(p, vec2(0.5), max(u_strip_size - 0.5, vec2(0.5)));
        color = texture2D(u_strip, nearest / u_strip_size);
    } else {
        p.y -= u_head;
        nearest = clamp(p, vec2(0.5), max(u_contents - 0.5, vec2(0.5)));
        color = texture2D(u_texture, nearest / u_texture_size);
    }
    return mix(color, u_fill, smoothstep(0.5, 72.0, distance(p, nearest)));
}
#endif

#ifdef SHADOW
uniform vec2 u_offset;
uniform float u_spread;
#endif

void main() {
    vec2 dx = dFdx(v_local);
    vec2 dy = dFdy(v_local);
    float pixel = max(0.5 * (length(dx) + length(dy)), 0.0001);
    float outer = coverage(box(v_local, u_size, u_radius), pixel);

#ifdef SHADOW
    float d = box(v_local - u_offset, u_size, u_radius + u_spread * 0.25);
    float shade = 1.0 - smoothstep(-0.55 * u_spread, u_spread, d);
    gl_FragColor = u_color * (shade * shade * (1.0 - outer) * u_alpha);
#else
    vec2 p = v_local - u_border;
    float inner_radius = max(u_radius - u_border, 0.0);
    float inner = coverage(box(p, u_size - 2.0 * u_border, inner_radius), pixel);

#ifdef CONTENTS
    vec4 inside;
    if (u_supersample > 0.5) {
        inside = 0.25 * (contents(p + 0.125 * dx + 0.375 * dy)
                       + contents(p - 0.375 * dx + 0.125 * dy)
                       + contents(p + 0.375 * dx - 0.125 * dy)
                       + contents(p - 0.125 * dx - 0.375 * dy));
    } else {
        inside = contents(p);
    }
#else
    vec4 inside = u_fill;
#endif

    float along = clamp(dot(v_local / u_size, vec2(0.5)), 0.0, 1.0);
    vec4 border = mix(u_color, u_color_end, along);
    gl_FragColor = mix(border, inside, inner) * (outer * u_alpha);
#endif
}
