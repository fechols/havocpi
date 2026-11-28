#version 450
#extension GL_GOOGLE_include_directive : require
#include "mon_globals.glsl"
#include "mon_common.glsl"
// Chopper 2's cheaper pass: the three guns converged (three fetches, not nine).
#define CONVERGED 1
#include "mon_spot.glsl"
