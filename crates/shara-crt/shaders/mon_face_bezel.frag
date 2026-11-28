#version 450
#extension GL_GOOGLE_include_directive : require
#include "mon_globals.glsl"
#include "mon_common.glsl"
#include "mon_geo.glsl"
// The Monitor tier's bezel, outside the glass, for an sRGB output (mon_face.glsl).
#define FACE_BEZEL 1
#include "mon_face.glsl"
