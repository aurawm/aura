uniform mat3 u_projection;

// Where the vertex is on the output, and which point of the undeformed window
// it shows. Both in physical px.
attribute vec2 a_position;
attribute vec2 a_local;

varying vec2 v_local;
varying vec2 v_place;

void main() {
    gl_Position = vec4((u_projection * vec3(a_position, 1.0)).xy, 0.0, 1.0);
    v_local = a_local;
    v_place = a_position;
}
