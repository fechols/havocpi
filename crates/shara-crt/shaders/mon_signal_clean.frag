#version 450
#extension GL_GOOGLE_include_directive : require
#include "mon_globals.glsl"
#include "mon_common.glsl"
// Chopper 2's cheaper pass: without the noise and the hum (the game's dither is the picture's noise).
#define SIGNAL_CLEAN 1
#include "mon_signal.glsl"
