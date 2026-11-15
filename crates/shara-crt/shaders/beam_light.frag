#version 450
#extension GL_GOOGLE_include_directive : require
#include "globals.glsl"
// The beam for a tube whose mask or curvature is on (beam.glsl): the guns' light, for composite.frag.
#define OUTPUT_LIGHT
#include "beam.glsl"
