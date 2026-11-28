#version 450
#extension GL_GOOGLE_include_directive : require
#extension GL_EXT_control_flow_attributes : require
#include "mon_globals.glsl"
#include "mon_common.glsl"
// Chopper 2's cheaper pass: the guns converged and the two nearest lines, not three.
#define BEAM_TWO_LINES 1
#define CONVERGED 1
#include "mon_beam.glsl"
