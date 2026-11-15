#version 450
#extension GL_GOOGLE_include_directive : require
#include "globals.glsl"
// The beam for an HDR10 output (beam.glsl): BT.2020 primaries, the PQ curve.
#define OUTPUT_HDR
#include "beam.glsl"
