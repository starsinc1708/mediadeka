struct NagaConstants {
    int first_vertex;
    int first_instance;
    uint other;
};
cbuffer _NagaConstants_block : register(b3) { NagaConstants _NagaConstants; }

struct GpuiShaderGlobals {
    float2 viewport_size;
    uint premultiplied_alpha;
    uint pad;
};

struct GpuiShaderInstance {
    uint order;
    uint shader;
    float opacity;
    float time;
    float2 bounds_origin;
    float2 bounds_size;
    float2 mask_origin;
    float2 mask_size;
    float4 corner_radii;
    float scale_factor;
    uint pad0_;
    uint pad1_;
    uint pad2_;
    float4 params[4];
    float4 colors[4];
};

struct ShaderInput {
    float2 position;
    float2 size;
    float2 uv;
    float2 device_position;
    float2 device_size;
    float2 frag_coord;
    float scale_factor;
    float time;
    float distance_;
    int _pad9_0;
    float4 corner_radii;
    float4 params[4];
    float4 colors[4];
};

struct GpuiShaderVarying {
    float4 position : SV_Position;
    nointerpolation uint instance : LOC0;
};

struct VisualField {
    uint pattern_a;
    uint pattern_b;
    float mix;
    float seed;
    float scale;
    float speed;
    float rotation;
    float intensity;
    float distortion;
    float softness;
    float complexity;
    float coverage;
    uint flags;
    uint octaves;
};

struct AudioModulation {
    float bass;
    float mid;
    float treble;
    float light;
    float reflection;
    float dispersion;
    float pulse;
    float glitch;
};

struct Atmosphere {
    float time;
    int _pad1_0;
    int _pad1_1;
    int _pad1_2;
    float3 canvas;
    int _pad2_0;
    float3 hot;
    int _pad3_0;
    float3 rose;
    int _pad4_0;
    float3 blue;
    int _pad5_0;
    float3 cyan;
    int _pad6_0;
    float3 warm_light;
    float intensity;
    float energy;
    AudioModulation audio;
    VisualField context;
    int _end_pad_0;
};

struct GlassRay {
    float2 center_;
    float2 dispersion;
    float2 scatter;
    float bevel;
    int _end_pad_0;
};

struct PatternSample {
    float value;
    float coverage;
    float emission;
    float depth;
};

struct PatternPair {
    PatternSample first;
    PatternSample second;
};

struct PatternPalette {
    float3 colors[4];
    int _pad1_0;
    float3 highlight;
    int _pad2_0;
    float3 canvas;
    int _end_pad_0;
};

static const uint PULSE_SHIFT = 7u;
static const uint PULSE_MASK = 127u;
static const uint DOCK_SHIFT = 15u;
static const uint DOCK_MASK = 63u;
static const uint RASTER_SHIFT = 21u;
static const uint RASTER_MASK = 7u;
static const float DEBUG_MODE_STRIDE = 8192.0;
static const uint STUDIO_SCENE = 8u;
static const float2 STUDIO_SIZE = float2(800.0, 400.0);
static const float HERO_LIGHT_STRIDE = 32.0;
static const float SURFACE_STRIDE = 64.0;
static const float TITLEBAR_HEIGHT = 48.0;
static const float OPTICAL_EDGE_LIMIT = 6.0;
static const float ARTIST_STAGE_MAX_WIDTH = 1320.0;
static const uint PORTRAIT_LIGHT = 2u;
static const float LIBRARY_EXPOSURE = 0.3;
static const uint VISUAL_REFRACTION = 2u;
static const uint VISUAL_DISPERSION = 4u;
static const uint VISUAL_GLITCH = 32u;
static const float TRACK_GLITCH_SHIFT_PX = 8.0;
static const uint VISUAL_FLUTED = 1u;
static const float AIR_TO_GLASS = 0.6756757;
static const float TRACK_GLITCH_SPLIT_RATIO = 0.48;
static const uint VISUAL_BLOOM = 16u;
static const float3 GLASS_TINT = float3(0.09019608, 0.08235294, 0.11372549);
static const uint VISUAL_GRAIN = 8u;
static const uint VISUAL_VIGNETTE = 64u;
static const float3 NEUTRAL_CANVAS = float3(0.05490196, 0.05098039, 0.07058824);
static const float READING_LIGHT_KNEE = 0.025;
static const float READING_LIGHT_CEILING = 0.038;
static const float TRACK_GLITCH_SHADE = 0.22;

cbuffer gpui_globals : register(b2) { GpuiShaderGlobals gpui_globals; }
ByteAddressBuffer gpui_shader_instances : register(t2);

struct VertexOutput_gpui_shader_vertex {
    nointerpolation uint instance : LOC0;
    float4 position : SV_Position;
};

struct FragmentInput_gpui_shader_fragment {
    nointerpolation uint instance_1 : LOC0;
    float4 position_1 : SV_Position;
};

float sd_rounded_rect(float2 p, float2 half_size, float4 radii)
{
    float radius = (float)0;

    radius = ((p.y < 0.0) ? radii.y : radii.z);
    if ((p.x < 0.0)) {
        radius = ((p.y < 0.0) ? radii.x : radii.w);
    }
    float _e21 = radius;
    float2 corner = ((abs(p) - half_size) + (_e21).xx);
    float _e34 = radius;
    return ((length(max(corner, (0.0).xx)) + min(max(corner.x, corner.y), 0.0)) - _e34);
}

float coverage(float distance_, float scale_factor)
{
    return saturate((0.5 - (distance_ * scale_factor)));
}

float2 rotate(float2 v, float angle)
{
    float c_2 = cos(angle);
    float s = sin(angle);
    return float2(((c_2 * v.x) + (s * v.y)), ((c_2 * v.y) - (s * v.x)));
}

uint hash_u32_(uint x)
{
    uint h = (uint)0;

    h = ((x * 747796405u) + 2891336453u);
    uint _e6 = h;
    uint _e7 = h;
    uint _e13 = h;
    h = (((_e6 >> ((_e7 >> 28u) + 4u)) ^ _e13) * 277803737u);
    uint _e17 = h;
    uint _e20 = h;
    return ((_e17 >> 22u) ^ _e20);
}

uint hash2d_u32_(int2 cell)
{
    const uint _e8 = hash_u32_((asuint(cell.x) + (asuint(cell.y) * 2654435769u)));
    return _e8;
}

float hash2d(int2 cell_1)
{
    const uint _e1 = hash2d_u32_(cell_1);
    return (float((_e1 >> 8u)) / 16777216.0);
}

float2 hash2d_vec(int2 cell_2)
{
    const uint _e1 = hash2d_u32_(cell_2);
    const uint _e4 = hash_u32_((_e1 + 1663821227u));
    return (float2(float((_e1 >> 8u)), float((_e4 >> 8u))) / (16777216.0).xx);
}

float gpui_cell_hash(int2 cell_3)
{
    float2 p_1 = (float2)0;

    p_1 = frac((float2(cell_3) * float2(0.1618034, 0.2718282)));
    float2 _e8 = p_1;
    float2 _e9 = p_1;
    float2 _e10 = p_1;
    p_1 = (_e8 + (dot(_e9, (_e10.yx + float2(41.31, 17.47)))).xx);
    float _e20 = p_1.x;
    float _e22 = p_1.y;
    return frac(((_e20 * _e22) * 95.4307));
}

float2 gpui_quintic(float2 t)
{
    return (((t * t) * t) * ((t * ((t * 6.0) - (15.0).xx)) + (10.0).xx));
}

int2 naga_f2i32(float2 value) {
    return int2(clamp(value, -2147483600.0, 2147483500.0));
}

float value_noise(float2 p_2)
{
    int2 cell_6 = naga_f2i32(floor(p_2));
    const float2 _e4 = gpui_quintic(frac(p_2));
    const float _e5 = gpui_cell_hash(cell_6);
    const float _e10 = gpui_cell_hash(asint(asuint(cell_6) + asuint(int2(int(1), int(0)))));
    const float _e15 = gpui_cell_hash(asint(asuint(cell_6) + asuint(int2(int(0), int(1)))));
    const float _e20 = gpui_cell_hash(asint(asuint(cell_6) + asuint(int2(int(1), int(1)))));
    return lerp(lerp(_e5, _e10, _e4.x), lerp(_e15, _e20, _e4.x), _e4.y);
}

uint naga_f2u32(float value) {
    return uint(clamp(value, 0.0, 4294967000.0));
}

float gpui_gradient(int2 cell_4, float2 offset)
{
    const float _e2 = gpui_cell_hash(cell_4);
    uint h_1 = naga_f2u32((_e2 * 16.0));
    float x_2 = (((h_1 & 1u) != 0u) ? 1.0 : -1.0);
    float y_1 = (((h_1 & 2u) != 0u) ? 1.0 : -1.0);
    float2 axis = (((h_1 & 8u) != 0u) ? float2(0.0, y_1) : float2(x_2, 0.0));
    float2 gradient = (((h_1 & 4u) != 0u) ? (float2(x_2, y_1) * 0.70710677) : axis);
    return dot(gradient, offset);
}

float gradient_noise(float2 p_3)
{
    int2 cell_7 = naga_f2i32(floor(p_3));
    float2 local_18 = frac(p_3);
    const float2 _e4 = gpui_quintic(local_18);
    const float _e5 = gpui_gradient(cell_7, local_18);
    const float _e14 = gpui_gradient(asint(asuint(cell_7) + asuint(int2(int(1), int(0)))), (local_18 - float2(1.0, 0.0)));
    const float _e23 = gpui_gradient(asint(asuint(cell_7) + asuint(int2(int(0), int(1)))), (local_18 - float2(0.0, 1.0)));
    const float _e32 = gpui_gradient(asint(asuint(cell_7) + asuint(int2(int(1), int(1)))), (local_18 - float2(1.0, 1.0)));
    return (lerp(lerp(_e5, _e14, _e4.x), lerp(_e23, _e32, _e4.x), _e4.y) * 1.4142);
}

float fbm(float2 p_4, int octaves)
{
    float total = 0.0;
    float amplitude = 0.5;
    float2 point_ = (float2)0;
    float weight = 0.0;
    int octave = int(0);

    point_ = p_4;
    uint2 loop_bound = uint2(4294967295u, 4294967295u);
    bool loop_init = true;
    while(true) {
        if (all(loop_bound == uint2(0u, 0u))) { break; }
        loop_bound -= uint2(loop_bound.y == 0u, 1u);
        if (!loop_init) {
            int _e35 = octave;
            octave = asint(asuint(_e35) + asuint(int(1)));
        }
        loop_init = false;
        int _e11 = octave;
        if ((_e11 < octaves)) {
        } else {
            break;
        }
        {
            float _e13 = total;
            float2 _e14 = point_;
            const float _e15 = gradient_noise(_e14);
            float _e16 = amplitude;
            total = (_e13 + (_e15 * _e16));
            float _e19 = weight;
            float _e20 = amplitude;
            weight = (_e19 + _e20);
            float2 _e22 = point_;
            const float2 _e24 = rotate(_e22, 0.6435);
            point_ = ((_e24 * 2.03) + float2(17.13, -9.71));
            float _e31 = amplitude;
            amplitude = (_e31 * 0.5);
        }
    }
    float _e37 = total;
    float _e38 = weight;
    return (_e37 / max(_e38, 0.0001));
}

float bayer(uint2 cell_5, uint bits)
{
    uint rank = 0u;
    uint bit = 0u;

    uint depth_2 = clamp(bits, 1u, 4u);
    uint2 loop_bound_1 = uint2(4294967295u, 4294967295u);
    bool loop_init_1 = true;
    while(true) {
        if (all(loop_bound_1 == uint2(0u, 0u))) { break; }
        loop_bound_1 -= uint2(loop_bound_1.y == 0u, 1u);
        if (!loop_init_1) {
            uint _e30 = bit;
            bit = (_e30 + 1u);
        }
        loop_init_1 = false;
        uint _e9 = bit;
        if ((_e9 < depth_2)) {
        } else {
            break;
        }
        {
            uint _e12 = bit;
            uint x_3 = ((cell_5.x >> _e12) & 1u);
            uint _e17 = bit;
            uint y_2 = ((cell_5.y >> _e17) & 1u);
            uint _e21 = rank;
            rank = (((_e21 * 4u) + (2u * (x_3 ^ y_2))) + y_2);
        }
    }
    float side = float((1u << depth_2));
    uint _e35 = rank;
    return ((float(_e35) + 0.5) / (side * side));
}

float interleaved_noise(float2 frag_coord)
{
    return frac((52.982918 * frac(dot(floor(frag_coord), float2(0.06711056, 0.00583715)))));
}

float3 dither(float3 rgb, float2 frag_coord_1)
{
    const float _e2 = interleaved_noise(frag_coord_1);
    const float _e7 = interleaved_noise((frag_coord_1 + float2(113.0, 71.0)));
    return (rgb + ((((_e2 + _e7) - 1.0) / 255.0)).xxx);
}

float3 srgb_to_linear(float3 srgb)
{
    float3 low = (srgb / (12.92).xxx);
    float3 high = pow(((srgb + (0.055).xxx) / (1.055).xxx), (2.4).xxx);
    return ((srgb <= (0.04045).xxx) ? low : high);
}

float3 linear_to_srgb(float3 linear_)
{
    float3 clamped = max(linear_, (0.0).xxx);
    float3 low_1 = (clamped * 12.92);
    float3 high_1 = ((1.055 * pow(clamped, (0.41666666).xxx)) - (0.055).xxx);
    return ((clamped <= (0.0031308).xxx) ? low_1 : high_1);
}

float3 linear_to_oklab(float3 c)
{
    float l = (((0.41222146 * c.x) + (0.53633255 * c.y)) + (0.051445995 * c.z));
    float m = (((0.2119035 * c.x) + (0.6806995 * c.y)) + (0.10739696 * c.z));
    float s_1 = (((0.08830246 * c.x) + (0.28171885 * c.y)) + (0.6299787 * c.z));
    float3 lms = pow(max(float3(l, m, s_1), (0.0).xxx), (0.33333334).xxx);
    return float3((((0.21045426 * lms.x) + (0.7936178 * lms.y)) - (0.004072047 * lms.z)), (((1.9779985 * lms.x) - (2.4285922 * lms.y)) + (0.4505937 * lms.z)), (((0.025904037 * lms.x) + (0.78277177 * lms.y)) - (0.80867577 * lms.z)));
}

float3 oklab_to_linear(float3 c_1)
{
    float l_1 = ((c_1.x + (0.39633778 * c_1.y)) + (0.21580376 * c_1.z));
    float m_1 = ((c_1.x - (0.105561346 * c_1.y)) - (0.06385417 * c_1.z));
    float s_2 = ((c_1.x - (0.08948418 * c_1.y)) - (1.2914855 * c_1.z));
    float3 lms_1 = float3(l_1, m_1, s_2);
    float3 cubed = ((lms_1 * lms_1) * lms_1);
    return float3((((4.0767417 * cubed.x) - (3.3077116 * cubed.y)) + (0.23096994 * cubed.z)), (((-1.268438 * cubed.x) + (2.6097574 * cubed.y)) - (0.34131938 * cubed.z)), (((-0.0041960864 * cubed.x) - (0.7034186 * cubed.y)) + (1.7076147 * cubed.z)));
}

float3 mix_oklab(float3 a, float3 b, float t_1)
{
    const float3 _e3 = srgb_to_linear(a);
    const float3 _e4 = linear_to_oklab(_e3);
    const float3 _e5 = srgb_to_linear(b);
    const float3 _e6 = linear_to_oklab(_e5);
    const float3 _e8 = oklab_to_linear(lerp(_e4, _e6, t_1));
    const float3 _e9 = linear_to_srgb(_e8);
    return _e9;
}

typedef float4 ret_Constructarray4_float4_[4];
ret_Constructarray4_float4_ Constructarray4_float4_(float4 arg0, float4 arg1, float4 arg2, float4 arg3) {
    float4 ret[4] = { arg0, arg1, arg2, arg3 };
    return ret;
}

GpuiShaderInstance ConstructGpuiShaderInstance(uint arg0, uint arg1, float arg2, float arg3, float2 arg4, float2 arg5, float2 arg6, float2 arg7, float4 arg8, float arg9, uint arg10, uint arg11, uint arg12, float4 arg13[4], float4 arg14[4]) {
    GpuiShaderInstance ret = (GpuiShaderInstance)0;
    ret.order = arg0;
    ret.shader = arg1;
    ret.opacity = arg2;
    ret.time = arg3;
    ret.bounds_origin = arg4;
    ret.bounds_size = arg5;
    ret.mask_origin = arg6;
    ret.mask_size = arg7;
    ret.corner_radii = arg8;
    ret.scale_factor = arg9;
    ret.pad0_ = arg10;
    ret.pad1_ = arg11;
    ret.pad2_ = arg12;
    ret.params = arg13;
    ret.colors = arg14;
    return ret;
}

GpuiShaderInstance gpui_load_shader_instance(uint index)
{
    GpuiShaderInstance _e3 = ConstructGpuiShaderInstance(asuint(gpui_shader_instances.Load(index*208+0)), asuint(gpui_shader_instances.Load(index*208+4)), asfloat(gpui_shader_instances.Load(index*208+8)), asfloat(gpui_shader_instances.Load(index*208+12)), asfloat(gpui_shader_instances.Load2(index*208+16)), asfloat(gpui_shader_instances.Load2(index*208+24)), asfloat(gpui_shader_instances.Load2(index*208+32)), asfloat(gpui_shader_instances.Load2(index*208+40)), asfloat(gpui_shader_instances.Load4(index*208+48)), asfloat(gpui_shader_instances.Load(index*208+64)), asuint(gpui_shader_instances.Load(index*208+68)), asuint(gpui_shader_instances.Load(index*208+72)), asuint(gpui_shader_instances.Load(index*208+76)), Constructarray4_float4_(asfloat(gpui_shader_instances.Load4(index*208+80+0)), asfloat(gpui_shader_instances.Load4(index*208+80+16)), asfloat(gpui_shader_instances.Load4(index*208+80+32)), asfloat(gpui_shader_instances.Load4(index*208+80+48))), Constructarray4_float4_(asfloat(gpui_shader_instances.Load4(index*208+144+0)), asfloat(gpui_shader_instances.Load4(index*208+144+16)), asfloat(gpui_shader_instances.Load4(index*208+144+32)), asfloat(gpui_shader_instances.Load4(index*208+144+48))));
    const GpuiShaderInstance gpuishaderinstance = _e3;
    return gpuishaderinstance;
}

uint visual_word(float lane)
{
    return naga_f2u32(round((lane * 16777216.0)));
}

uint visual_byte(float lane_1, uint shift)
{
    const uint _e2 = visual_word(lane_1);
    return ((_e2 >> shift) & 255u);
}

float visual_six(float lane_2, uint shift_1)
{
    const uint _e2 = visual_word(lane_2);
    return (float(((_e2 >> shift_1) & 63u)) / 63.0);
}

VisualField ConstructVisualField(uint arg0, uint arg1, float arg2, float arg3, float arg4, float arg5, float arg6, float arg7, float arg8, float arg9, float arg10, float arg11, uint arg12, uint arg13) {
    VisualField ret = (VisualField)0;
    ret.pattern_a = arg0;
    ret.pattern_b = arg1;
    ret.mix = arg2;
    ret.seed = arg3;
    ret.scale = arg4;
    ret.speed = arg5;
    ret.rotation = arg6;
    ret.intensity = arg7;
    ret.distortion = arg8;
    ret.softness = arg9;
    ret.complexity = arg10;
    ret.coverage = arg11;
    ret.flags = arg12;
    ret.octaves = arg13;
    return ret;
}

VisualField visual_field(ShaderInput input_1, float coverage_1)
{
    float lane1_ = input_1.colors[1].w;
    float lane2_ = input_1.colors[2].w;
    float lane3_ = input_1.colors[3].w;
    const uint _e12 = visual_byte(lane3_, 8u);
    const uint _e16 = visual_byte(lane3_, 12u);
    const float _e20 = visual_six(lane2_, 18u);
    const uint _e22 = visual_byte(lane3_, 0u);
    const float _e25 = visual_six(lane1_, 0u);
    const float _e27 = visual_six(lane1_, 6u);
    const float _e29 = visual_six(lane1_, 12u);
    const float _e33 = visual_six(lane1_, 18u);
    const float _e35 = visual_six(lane2_, 0u);
    const float _e37 = visual_six(lane2_, 6u);
    const float _e39 = visual_six(lane2_, 12u);
    const uint _e41 = visual_byte(lane3_, 16u);
    const VisualField visualfield = ConstructVisualField((_e12 & 15u), (_e16 & 15u), _e20, float(_e22), _e25, _e27, (_e29 * 6.2831855), _e33, _e35, _e37, _e39, coverage_1, _e41, max(1u, min(2u, ((naga_f2u32(input_1.params[1].y) >> 2u) & 7u))));
    return visualfield;
}

AudioModulation ConstructAudioModulation(float arg0, float arg1, float arg2, float arg3, float arg4, float arg5, float arg6, float arg7) {
    AudioModulation ret = (AudioModulation)0;
    ret.bass = arg0;
    ret.mid = arg1;
    ret.treble = arg2;
    ret.light = arg3;
    ret.reflection = arg4;
    ret.dispersion = arg5;
    ret.pulse = arg6;
    ret.glitch = arg7;
    return ret;
}

AudioModulation visual_audio(ShaderInput input_2)
{
    const uint _e4 = visual_word(input_2.colors[0].w);
    uint optics = naga_f2u32(input_2.params[1].w);
    const AudioModulation audiomodulation = ConstructAudioModulation((float((_e4 & 31u)) / 31.0), (float(((_e4 >> 5u) & 31u)) / 31.0), (float(((_e4 >> 10u) & 31u)) / 31.0), (float(((_e4 >> 15u) & 31u)) / 31.0), (float(((_e4 >> 20u) & 15u)) / 15.0), (float(((optics >> 10u) & 31u)) / 31.0), (float(((optics >> 15u) & 31u)) / 31.0), (float(((optics >> 20u) & 15u)) / 15.0));
    return audiomodulation;
}

float3 unpack_rgb(float value)
{
    uint packed = naga_f2u32(value);
    return (float3(float((packed >> 16u)), float(((packed >> 8u) & 255u)), float((packed & 255u))) / (255.0).xxx);
}

Atmosphere ConstructAtmosphere(float arg0, float3 arg1, float3 arg2, float3 arg3, float3 arg4, float3 arg5, float3 arg6, float arg7, float arg8, AudioModulation arg9, VisualField arg10) {
    Atmosphere ret = (Atmosphere)0;
    ret.time = arg0;
    ret.canvas = arg1;
    ret.hot = arg2;
    ret.rose = arg3;
    ret.blue = arg4;
    ret.cyan = arg5;
    ret.warm_light = arg6;
    ret.intensity = arg7;
    ret.energy = arg8;
    ret.audio = arg9;
    ret.context = arg10;
    return ret;
}

Atmosphere atmosphere_for(ShaderInput input_3, float animated, float upper_weight, VisualField context)
{
    Atmosphere light = (Atmosphere)0;

    float4 references = input_3.params[2];
    const AudioModulation _e6 = visual_audio(input_3);
    const float3 _e9 = unpack_rgb(references.x);
    const float3 _e23 = unpack_rgb(references.y);
    light = ConstructAtmosphere(input_3.time, _e9, input_3.colors[0].xyz, input_3.colors[1].xyz, input_3.colors[2].xyz, input_3.colors[3].xyz, _e23, (lerp(0.82, 1.0, animated) * (1.0 + (0.26 * _e6.light))), _e6.light, _e6, context);
    if ((upper_weight > 0.0)) {
        float4 upper = input_3.params[3];
        float3 _e42 = light.canvas;
        const float3 _e44 = unpack_rgb(references.z);
        light.canvas = lerp(_e42, _e44, upper_weight);
        float3 _e48 = light.hot;
        const float3 _e50 = unpack_rgb(upper.x);
        light.hot = lerp(_e48, _e50, upper_weight);
        float3 _e54 = light.rose;
        const float3 _e56 = unpack_rgb(upper.y);
        light.rose = lerp(_e54, _e56, upper_weight);
        float3 _e60 = light.blue;
        const float3 _e62 = unpack_rgb(upper.z);
        light.blue = lerp(_e60, _e62, upper_weight);
        float3 _e66 = light.cyan;
        const float3 _e68 = unpack_rgb(upper.w);
        light.cyan = lerp(_e66, _e68, upper_weight);
        float3 _e72 = light.warm_light;
        const float3 _e74 = unpack_rgb(references.w);
        light.warm_light = lerp(_e72, _e74, upper_weight);
    }
    Atmosphere _e76 = light;
    const Atmosphere atmosphere = _e76;
    return atmosphere;
}

float corner_distance(float2 q, float radius_1)
{
    return ((length(max(q, (0.0).xx)) + min(max(q.x, q.y), 0.0)) - radius_1);
}

float shell_distance(float2 pixel, float2 size, float4 dims, float junction)
{
    float distance_1 = (float)0;

    float inset = dims.x;
    float2 p_22 = (pixel - (inset).xx);
    float2 area = max((size - ((2.0 * inset)).xx), (1.0).xx);
    if ((dims.y <= 0.0)) {
        if ((dims.z <= 0.0)) {
            return 1000000.0;
        }
        float2 half_extent = (float2(area.x, dims.z) * 0.5);
        float2 center_2 = float2(half_extent.x, (area.y - half_extent.y));
        const float _e36 = sd_rounded_rect((p_22 - center_2), half_extent, (min(dims.w, half_extent.y)).xxxx);
        return _e36;
    }
    float radius_2 = min(dims.w, (min(dims.y, dims.z) * 0.5));
    float top_of_player = (area.y - dims.z);
    float inner = clamp(junction, 0.0, min((area.x - dims.y), top_of_player));
    const float _e59 = sd_rounded_rect((p_22 - (area * 0.5)), (area * 0.5), (radius_2).xxxx);
    const float _e68 = corner_distance(float2(((dims.y + inner) - p_22.x), ((p_22.y - top_of_player) + inner)), inner);
    distance_1 = max(_e59, -(_e68));
    if ((p_22.y < radius_2)) {
        float2 sidebar_cap = (p_22 - float2((dims.y - radius_2), radius_2));
        float _e78 = distance_1;
        const float _e83 = corner_distance(float2(sidebar_cap.x, -(sidebar_cap.y)), radius_2);
        distance_1 = max(_e78, _e83);
    }
    if ((p_22.x > (area.x - radius_2))) {
        float2 bar_cap = (p_22 - float2((area.x - radius_2), (top_of_player + radius_2)));
        float _e94 = distance_1;
        const float _e99 = corner_distance(float2(bar_cap.x, -(bar_cap.y)), radius_2);
        distance_1 = max(_e94, _e99);
    }
    float _e101 = distance_1;
    return _e101;
}

float dock_distance(float2 pixel_1, float2 size_1, float4 dims_1, float width, float junction_1)
{
    bool local = (bool)0;

    float2 p_23 = (pixel_1 - (dims_1.x).xx);
    float2 area_1 = (size_1 - ((2.0 * dims_1.x)).xx);
    float player = (area_1.y - dims_1.z);
    if (!((width <= 0.0))) {
        local = (player <= TITLEBAR_HEIGHT);
    } else {
        local = true;
    }
    bool _e24 = local;
    if (_e24) {
        return 1000000.0;
    }
    float dock_left = (area_1.x - width);
    float cap = min((dims_1.w * 0.5), (width * 0.5));
    float inner_1 = clamp(junction_1, 0.0, min(((dock_left - dims_1.y) * 0.5), ((player - TITLEBAR_HEIGHT) - cap)));
    float outer_radius = min(dims_1.w, (min(dims_1.y, dims_1.z) * 0.5));
    const float _e57 = sd_rounded_rect((p_23 - (area_1 * 0.5)), (area_1 * 0.5), (outer_radius).xxxx);
    const float _e65 = corner_distance(float2(((p_23.x - dock_left) + inner_1), ((p_23.y - player) + inner_1)), inner_1);
    const float _e82 = corner_distance(float2((abs((p_23.x - (area_1.x - (width * 0.5)))) - ((width * 0.5) - cap)), ((TITLEBAR_HEIGHT + cap) - p_23.y)), cap);
    float top = ((p_23.y < (TITLEBAR_HEIGHT + cap)) ? _e82 : (TITLEBAR_HEIGHT - p_23.y));
    return max(max(_e57, -(_e65)), top);
}

float visual_noise(float2 p_5)
{
    const float _e1 = value_noise(p_5);
    return ((_e1 * 2.0) - 1.0);
}

float visual_fbm(float2 p_6, int octaves_1)
{
    float total_1 = (float)0;
    float weight_1 = 0.5;

    const float _e2 = visual_noise(p_6);
    total_1 = (_e2 * 0.5);
    if ((octaves_1 >= int(2))) {
        const float2 _e11 = rotate(p_6, 0.6435);
        float2 point_1 = ((_e11 * 2.03) + float2(17.13, -9.71));
        float _e18 = total_1;
        const float _e19 = visual_noise(point_1);
        total_1 = (_e18 + (_e19 * 0.25));
        float _e23 = weight_1;
        weight_1 = (_e23 + 0.25);
    }
    float _e26 = total_1;
    float _e27 = weight_1;
    return (_e26 / _e27);
}

float2 domain_warp(float2 uv, float time, float mid, int octaves_2)
{
    float2 drift_1 = (float2(0.031, -0.025) * time);
    const float2 _e13 = rotate((uv * float2(2.65, 1.72)), -0.34);
    float2 crossflow = float2(sin(((5.2 * uv.y) + (0.9 * uv.x))), sin(((5.5 * uv.x) - (2.3 * uv.y))));
    float2 folded = ((_e13 + (0.59 * crossflow)) + drift_1);
    float2 spectral_shift = ((mid * smoothstep(0.52, 0.9, uv.x)) * float2(0.023, -0.016));
    const float _e51 = visual_fbm((folded + float2(7.2, 1.3)), octaves_2);
    const float _e57 = visual_fbm((folded.yx + float2(2.8, 9.1)), octaves_2);
    return (spectral_shift + (float2(0.28, 0.22) * float2(_e51, _e57)));
}

float artwork_influence(float2 pixel_2, float2 size_2, float2 warp, bool portrait)
{
    float2 center_3 = float2((portrait ? min((size_2.x * 0.76), 1056.0) : clamp((size_2.x * 0.12), 58.0, 174.0)), clamp((size_2.y * 0.26), 62.0, 205.0));
    float2 radius_3 = float2(clamp((size_2.x * 0.43), 110.0, 720.0), clamp((size_2.y * 0.34), 84.0, 320.0));
    float2 p_24 = ((pixel_2 - center_3) / radius_3);
    float2 bend = float2((0.13 * sin(((p_24.y * 2.5) + p_24.x))), (0.14 * sin((p_24.x * 2.9))));
    const float2 _e60 = rotate(((p_24 + bend) + (warp * 1.15)), (portrait ? 0.29 : -0.23));
    float2 flow = (_e60 * float2(0.83, 1.16));
    return exp((-1.45 * dot(flow, flow)));
}

float light_field(float2 p_7, float2 center_, float2 radii_1)
{
    float2 d = ((p_7 - center_) / radii_1);
    return exp2(-(dot(d, d)));
}

float ribbon(float distance_2, float center_1, float width_1)
{
    float normalized = ((distance_2 - center_1) / width_1);
    return exp2((-(normalized) * normalized));
}

bool visual_flag(VisualField field, uint flag)
{
    return ((field.flags & flag) != 0u);
}

float4 edge_lighting(float distance_3, float2 normal, float2 pixel_3, float2 uv_1, float2 junction_2, float2 right_join, Atmosphere light_1, float scale, float pulse)
{
    float gleam = 0.0;
    float3 profile = (float3)0;
    bool local_1 = (bool)0;

    const float _e16 = light_field(pixel_3, (junction_2 + float2(33.0, -18.0)), float2(98.0, 78.0));
    const float _e24 = light_field(pixel_3, (right_join + float2(-33.0, -15.0)), float2(84.0, 68.0));
    const float _e31 = light_field(uv_1, float2(0.08, 0.12), float2(0.15, 0.33));
    const float _e38 = light_field(uv_1, float2(0.83, 0.96), float2(0.17, 0.11));
    const float _e42 = ribbon(uv_1.y, 0.27, 0.23);
    const float _e48 = ribbon((pixel_3.x - junction_2.x), 0.0, 14.0);
    float rail_key = ((_e42 * _e48) * max(normal.x, 0.0));
    float rail_rim = ((1.0 - smoothstep(0.0, 22.0, abs((pixel_3.x - junction_2.x)))) * max(normal.x, 0.0));
    const float _e70 = ribbon(uv_1.x, 0.56, 0.105);
    const float _e76 = ribbon((pixel_3.y - junction_2.y), 0.0, 15.0);
    float player_key = ((_e70 * _e76) * max(-(normal.y), 0.0));
    float reflection = ((((((0.56 * _e16) + (0.32 * _e24)) + (0.32 * _e31)) + (0.2 * _e38)) + (0.4 * rail_key)) + (0.58 * player_key));
    float incidence = max(dot(normal, float2(-0.56, -0.83)), 0.0);
    float fresnel = pow((1.0 - (0.53 * incidence)), 3.0);
    if ((pulse > 0.0)) {
        float envelope = (smoothstep(0.0, 0.23, pulse) * (1.0 - smoothstep(0.37, 1.0, pulse)));
        float2 center_4 = (junction_2 + float2(lerp(-16.0, 186.0, pulse), -8.0));
        const float _e134 = light_field(pixel_3, center_4, float2(89.0, 33.0));
        gleam = (envelope * _e134);
    }
    float _e142 = gleam;
    float3 warm = lerp((light_1.rose * 0.61), light_1.warm_light, min(1.0, ((0.88 * _e16) + (0.67 * _e142))));
    float3 cool = lerp((light_1.cyan * 0.73), light_1.warm_light, (0.3 * _e24));
    float3 color_3 = ((lerp(warm, cool, smoothstep(0.38, 0.9, uv_1.x)) * 0.24) + float3(0.44, 0.43, 0.48));
    float _e174 = gleam;
    float width_4 = max((0.65 / scale), ((0.48 + (0.42 * reflection)) + (0.24 * _e174)));
    float edge = ((distance_3 + 0.22) / width_4);
    float shoulder = (((distance_3 + 1.5) + (2.0 * reflection)) / max((0.76 / scale), (0.82 + (0.34 * reflection))));
    float bass_rim = ((0.22 * light_1.audio.pulse) * (_e16 + (0.5 * player_key)));
    profile = (exp2((-(edge) * edge))).xxx;
    const bool _e210 = visual_flag(light_1.context, VISUAL_REFRACTION);
    if (_e210) {
        const bool _e215 = visual_flag(light_1.context, VISUAL_DISPERSION);
        local_1 = _e215;
    } else {
        local_1 = false;
    }
    bool _e217 = local_1;
    if (_e217) {
        float curvature = (2.0 * abs((normal.x * normal.y)));
        float spread = (((0.09 + (0.08 * curvature)) + (0.12 * light_1.audio.dispersion)) / (width_4 * scale));
        float3 bands = ((edge).xxx + float3(spread, 0.0, -(spread)));
        profile = exp2((-(bands) * bands));
    }
    float3 _e243 = profile;
    float _e254 = gleam;
    float3 rim_2 = (_e243 * (((((0.14 + (0.12 * rail_rim)) + (fresnel * 0.08)) + (reflection * 0.48)) + (0.44 * _e254)) + bass_rim));
    float reflected = (exp2((-(shoulder) * shoulder)) * ((0.13 * reflection) + ((light_1.audio.reflection * 0.2) * _e16)));
    float3 energy = ((0.48 * rim_2) + ((0.32 * reflected)).xxx);
    float alpha = min(max(energy.x, max(energy.y, energy.z)), 1.0);
    return float4(((color_3 * energy) / (max(alpha, 0.0001)).xxx), alpha);
}

int naga_f2i32(float value) {
    return int(clamp(value, -2147483600.0, 2147483500.0));
}

float track_glitch(float2 pixel_4, float2 uv_2, float pulse_1, float dpi)
{
    float2 spot = ((uv_2 - float2(0.88, 0.27)) / float2(0.105, 0.107));
    float local_19 = (1.0 - smoothstep(0.52, 1.0, dot(spot, spot)));
    if ((local_19 <= 0.0)) {
        return 0.0;
    }
    float envelope_1 = (smoothstep(0.0, 0.2, pulse_1) * (1.0 - smoothstep(0.42, 0.88, pulse_1)));
    if ((envelope_1 <= 0.0)) {
        return 0.0;
    }
    int band = naga_f2i32(floor(((pixel_4.y * dpi) / 4.0)));
    int tick = naga_f2i32(floor((pulse_1 * 7.0)));
    const float _e44 = hash2d(int2(band, tick));
    float pick = ((_e44 * 2.0) - 1.0);
    return ((((TRACK_GLITCH_SHIFT_PX * pick) * smoothstep(0.65, 1.0, abs(pick))) * envelope_1) * local_19);
}

float audio_glitch(float2 pixel_5, float2 uv_3, float onset, float dpi_1, float time_1)
{
    float2 spot_1 = ((uv_3 - float2(0.88, 0.27)) / float2(0.12, 0.11));
    float local_20 = (1.0 - smoothstep(0.45, 1.0, dot(spot_1, spot_1)));
    int band_1 = naga_f2i32(floor(((pixel_5.y * dpi_1) / 5.0)));
    int tick_1 = naga_f2i32(floor((time_1 * 9.0)));
    const float _e32 = hash2d(int2(band_1, asint(asuint(tick_1) + asuint(int(541)))));
    float pick_1 = ((_e32 * 2.0) - 1.0);
    return ((((3.0 * onset) * pick_1) * smoothstep(0.72, 1.0, abs(pick_1))) * local_20);
}

float2 fluted_glass(float2 pixel_6, float2 uv_4, float2 junction_3, VisualField field_1)
{
    float far_right = (smoothstep(0.6, 0.84, uv_4.x) * (1.0 - smoothstep(0.43, 0.69, uv_4.y)));
    const float _e21 = light_field(uv_4, float2(0.76, 0.3), float2(0.05, 0.16));
    float curtain = (far_right * (1.0 - (0.65 * _e21)));
    const float _e30 = light_field(pixel_6, junction_3, float2(158.0, 114.0));
    float near_junction = (_e30 * 0.52);
    float page_lens = lerp(1.0, (0.72 + (0.62 * field_1.intensity)), field_1.coverage);
    float strength = max((curtain * page_lens), near_junction);
    if ((strength < 0.002)) {
        return (0.0).xx;
    }
    float groove_axis = ((pixel_6.x + (19.0 * sin(((uv_4.x * 15.2) + (uv_4.y * 4.8))))) + (14.0 * sin(((uv_4.x * 36.0) - (uv_4.y * 5.7)))));
    float variation_weight = (field_1.coverage * 0.45);
    float tilt = (variation_weight * lerp(-36.0, 36.0, (0.5 + (0.5 * sin(field_1.rotation)))));
    float pitch = (23.0 + (variation_weight * lerp(-5.0, 8.0, field_1.softness)));
    float ridge = ((groove_axis + (uv_4.y * tilt)) / pitch);
    const float _e98 = hash2d(int2(naga_f2i32(floor(ridge)), int(29)));
    float local_21 = ((frac(ridge) * 2.0) - 1.0);
    float seam = smoothstep(0.0, 0.2, (1.0 - abs(local_21)));
    float slope = ((local_21 * seam) * lerp(0.69, 0.95, _e98));
    float3 normal_5 = float3(slope, 0.0, sqrt((1.0 - (slope * slope))));
    float3 ray_2 = refract(float3(0.0, 0.0, -1.0), normal_5, AIR_TO_GLASS);
    float reach = (lerp(72.0, 105.0, _e98) * (0.82 + (0.18 * cos(((uv_4.y * 10.0) + (uv_4.x * 3.0))))));
    float flank = (smoothstep(0.1, 0.89, local_21) - smoothstep(0.18, 0.94, -(local_21)));
    return (strength * float2(((reach * ray_2.x) / -(ray_2.z)), (flank * seam)));
}

float3 flowing_light(float2 p_8, float2 drift, Atmosphere light_2)
{
    float3 bloom = (0.0).xxx;

    const float2 _e9 = rotate(((p_8 - float2(0.925, 0.15)) - drift), -0.48);
    float2 top_1 = (_e9 / float2(0.22, 0.31));
    float top_fold = (length(float2((top_1.x + ((0.29 * top_1.y) * top_1.y)), top_1.y)) - 0.8);
    float warm_face = (1.0 - smoothstep(-0.46, 0.62, (top_1.y + (0.38 * top_1.x))));
    const float _e38 = ribbon(top_fold, -0.15, 0.23);
    const float _e41 = ribbon(top_fold, -0.005, 0.08);
    const float _e44 = ribbon(top_fold, 0.078, 0.124);
    float3 top_light = (((_e38 * lerp((0.16 * light_2.rose), (0.44 * light_2.hot), warm_face)) + ((_e41 * lerp(0.14, 0.24, warm_face)) * light_2.warm_light)) + ((_e44 * lerp(0.35, 0.15, warm_face)) * light_2.cyan));
    const float2 _e74 = rotate(((p_8 - float2(1.04, 0.57)) + drift.yx), 0.63);
    float2 lower = (_e74 / float2(0.3, 0.36));
    float lower_fold = (length(float2(lower.x, (lower.y - (0.42 * sin((2.1 * lower.x)))))) - 0.83);
    const float _e94 = ribbon(lower_fold, -0.24, 0.22);
    const float _e97 = ribbon(lower_fold, 0.07, 0.108);
    const float _e100 = ribbon(lower_fold, 0.17, 0.13);
    float reflect_ = smoothstep(-0.55, 0.58, (lower.y - (lower.x * 0.72)));
    float interference = (sin(dot(lower, float2(9.7, 8.8))) * sin((dot(lower, float2(-7.5, 12.0)) + 0.7)));
    float3 lower_light = ((((0.1 * _e94) * light_2.blue) + ((_e97 * lerp((0.11 * light_2.rose), (0.29 * light_2.cyan), reflect_)) * (0.94 + (0.06 * interference)))) + ((_e100 * lerp(0.12, 0.19, reflect_)) * light_2.blue));
    const bool _e152 = visual_flag(light_2.context, VISUAL_BLOOM);
    if (_e152) {
        const float _e155 = ribbon(top_fold, -0.005, 0.17);
        const float _e158 = ribbon(lower_fold, 0.07, 0.21);
        bloom = ((((0.065 * _e155) * light_2.warm_light) + ((0.045 * _e158) * light_2.cyan)) * (1.0 + (0.22 * light_2.audio.light)));
    }
    float3 _e176 = bloom;
    return ((top_light + lower_light) + _e176);
}

float3 atmosphere_sample(float2 uv_5, float2 warp_1, Atmosphere light_3)
{
    float2 p_25 = (uv_5 + warp_1);
    float slow = (light_3.time * 0.075);
    float2 drift_2 = float2((0.043 * sin(slow)), (0.031 * sin((slow * 0.73))));
    const float _e23 = light_field(p_25, (float2(0.79, 0.105) + drift_2), float2(0.19, 0.17));
    const float _e30 = light_field(p_25, float2(1.05, 0.67), float2(0.31, 0.42));
    const float _e37 = light_field(p_25, float2(0.08, 0.1), float2(0.23, 0.4));
    const float3 _e47 = flowing_light(p_25, drift_2, light_3);
    float3 shade_1 = ((((0.12 * _e23) * light_3.hot) + ((0.07 * _e30) * light_3.blue)) + _e47);
    float center_dim = smoothstep(0.48, 0.91, uv_5.x);
    float3 field_15 = (shade_1 * center_dim);
    return (light_3.canvas + (light_3.intensity * (field_15 + ((0.032 * _e37) * light_3.rose))));
}

float bevel_width(float2 pixel_7, float2 normal_1, float2 junction_4, float2 right_join_1)
{
    const float _e11 = light_field(pixel_7, (junction_4 + float2(15.0, -14.0)), float2(88.0, 94.0));
    const float _e19 = light_field(pixel_7, (right_join_1 + float2(-15.0, -14.0)), float2(74.0, 88.0));
    float diagonal = (2.0 * abs((normal_1.x * normal_1.y)));
    return (((5.5 + (3.5 * abs(normal_1.y))) + (7.0 * max(_e11, _e19))) + (3.0 * diagonal));
}

float guided_light(float2 pixel_8, float2 junction_5)
{
    float2 p_26 = (pixel_8 - junction_5);
    float along_player = ((max(p_26.x, 0.0) * 0.0035) + (abs((p_26.y - 26.0)) * 0.02));
    float along_rail = ((max(-(p_26.y), 0.0) * 0.005) + (abs((p_26.x + 20.0)) * 0.024));
    float on_player = smoothstep(-32.0, 34.0, p_26.y);
    return exp2(-(lerp(along_rail, along_player, on_player)));
}

float3 chromatic_edge(float3 sampled, float2 ray, float2 offset_1, float2 warp_2, Atmosphere light_4)
{
    const float3 _e6 = atmosphere_sample((ray + offset_1), warp_2, light_4);
    float red = _e6.x;
    const float3 _e9 = atmosphere_sample((ray - offset_1), warp_2, light_4);
    float blue = _e9.z;
    return float3(red, sampled.y, blue);
}

GlassRay ConstructGlassRay(float2 arg0, float2 arg1, float2 arg2, float arg3) {
    GlassRay ret = (GlassRay)0;
    ret.center_ = arg0;
    ret.dispersion = arg1;
    ret.scatter = arg2;
    ret.bevel = arg3;
    return ret;
}

GlassRay glass_ray(float2 uv_6, float2 normal_2, float depth, float width_2, float2 flutes, float2 dimensions, float scale_1)
{
    float bevel = (1.0 - smoothstep(0.0, width_2, depth));
    float slope_1 = (0.86 * bevel);
    float3 face = normalize(float3((normal_2 * slope_1), sqrt((1.0 - (slope_1 * slope_1)))));
    float3 transmitted_1 = refract(float3(0.0, 0.0, -1.0), face, 0.6756757);
    float2 prism = ((transmitted_1.xy * (21.0 + (12.0 * bevel))) / (max(0.5, -(transmitted_1.z))).xx);
    float2 ribs = float2((0.58 * flutes.x), (0.3 * flutes.y));
    float curvature_1 = min(1.0, (2.0 * abs((normal_2.x * normal_2.y))));
    float2 dispersion = (((normal_2 * bevel) * (0.22 + (1.4 * curvature_1))) / (scale_1).xx);
    float2 tangent = float2(normal_2.y, -(normal_2.x));
    float2 scatter = ((lerp(float2(0.24, 1.0), tangent, bevel) * (3.5 + (6.0 * bevel))) / dimensions);
    const GlassRay glassray = ConstructGlassRay((uv_6 + ((prism + ribs) / dimensions)), (dispersion / dimensions), scatter, bevel);
    return glassray;
}

float3 glass_tint(float3 sampled_1, float depth_1, float width_3, float2 normal_3, float lamp, Atmosphere light_5, float reading_grade, float header_weight, float opacity)
{
    float tint = clamp(((lerp(0.36, 0.75, reading_grade) + (0.16 * header_weight)) + (0.44 * (opacity - 0.5))), 0.16, 0.96);
    float3 fill = lerp(sampled_1, GLASS_TINT, tint);
    float inner_2 = ((depth_1 - (width_3 * 0.76)) / max((width_3 * 0.69), 2.0));
    float occlusion = (exp2((-(inner_2) * inner_2)) * (0.2 + (0.075 * max(normal_3.y, 0.0))));
    float3 scatter_1 = (lamp * (((0.025 * light_5.hot) + (0.02 * light_5.rose)) + (0.02 * light_5.cyan)));
    return ((fill * (1.0 - occlusion)) + (scatter_1 * (0.62 + (0.38 * light_5.intensity))));
}

float3 inspect_surface(uint mode, float distance_4, float2 normal_4, float mask, float2 uv_7, float2 offset_2, float4 rim)
{
    switch(mode) {
        case 1u: {
            float magnitude = smoothstep(0.0, 64.0, abs(distance_4));
            float3 side_1 = ((distance_4 > 0.0) ? float3(0.92, 0.36, 0.17) : float3(0.2, 0.44, 0.9));
            return lerp((1.0).xxx, side_1, magnitude);
        }
        case 2u: {
            float near = (1.0 - smoothstep(24.0, 60.0, abs(distance_4)));
            return lerp((0.1).xxx, float3(((normal_4 * 0.5) + (0.5).xx), 0.55), near);
        }
        case 3u: {
            return (mask).xxx;
        }
        case 4u: {
            float2 grid = abs((frac(((uv_7 * 16.0) + (0.5).xx)) - (0.5).xx));
            float line_ = (1.0 - smoothstep(0.0, 0.018, min(grid.x, grid.y)));
            return lerp(float3(uv_7, 0.2), (1.0).xxx, (line_ * 0.45));
        }
        case 5u: {
            return float3(clamp(((offset_2 / (64.0).xx) + (0.5).xx), (0.0).xx, (1.0).xx), 0.5);
        }
        default: {
            return (rim.xyz * rim.w);
        }
    }
}

float film_grain(float2 coord, float2 uv_8, float time_2, float animated_1, float raster_scale)
{
    int tick_2 = naga_f2i32(((animated_1 > 0.5) ? floor((time_2 * 24.0)) : 0.0));
    int2 cell_8 = naga_f2i32(floor((coord / (max(raster_scale, 0.25)).xx)));
    int2 phase = int2(asint(asuint(tick_2) * asuint(int(17))), asint(asuint(tick_2) * asuint(int(31))));
    const float _e25 = hash2d(asint(asuint(cell_8) + asuint(phase)));
    const float _e31 = hash2d(asint(asuint(asint(asuint(cell_8) + asuint(phase))) + asuint(int2(int(37), int(101)))));
    float grain_1 = ((_e25 + _e31) - 1.0);
    float fade = smoothstep(0.28, 0.91, uv_8.x);
    return (grain_1 * lerp(0.004, 0.014, fade));
}

PatternSample ConstructPatternSample(float arg0, float arg1, float arg2, float arg3) {
    PatternSample ret = (PatternSample)0;
    ret.value = arg0;
    ret.coverage = arg1;
    ret.emission = arg2;
    ret.depth = arg3;
    return ret;
}

PatternSample pattern_thermal_flow(float2 p_9, float t_2, VisualField field_2)
{
    float seed = (field_2.seed * 0.017);
    float2 drift_3 = (float2(sin(((t_2 * 0.13) + seed)), cos(((t_2 * 0.11) - seed))) * 0.16);
    float2 domain = (p_9 + drift_3);
    int octaves_3 = int(field_2.octaves);
    const float _e23 = visual_fbm((domain + float2(seed, 0.0)), octaves_3);
    const float _e29 = visual_fbm((domain + float2((5.2 + seed), 1.3)), octaves_3);
    float2 q_1 = float2(_e23, _e29);
    float2 warped = (domain + (3.2 * q_1));
    const float _e34 = visual_fbm(warped, octaves_3);
    float fine = (0.5 + (0.5 * sin(((((warped.x * 6.1) - (warped.y * 4.7)) + (_e34 * 5.0)) + (t_2 * 0.12)))));
    float broad01_ = (0.5 + (0.5 * _e34));
    float fold = abs((broad01_ - 0.52));
    float band_2 = exp2(-(pow((fold / lerp(0.18, 0.075, field_2.softness)), 2.0)));
    float glow = (smoothstep(0.24, 0.84, broad01_) * (0.65 + (0.35 * fine)));
    float value_1 = clamp(((glow * 0.68) + (band_2 * 0.72)), 0.0, 1.0);
    float coverage_2 = smoothstep(0.03, 0.36, (glow + (band_2 * 0.85)));
    float emission = clamp(((band_2 * 0.62) + (pow(max((fine - 0.4), 0.0), 2.0) * 1.1)), 0.0, 1.0);
    const PatternSample patternsample = ConstructPatternSample(value_1, coverage_2, emission, _e34);
    return patternsample;
}

PatternSample pattern_fluted_glass(float2 p_10, float t_3, VisualField field_3)
{
    float drift_4 = (sin((t_3 * 0.18)) * 0.15);
    float axis_1 = ((p_10.x + ((field_3.distortion * 0.25) * sin(((p_10.y * 2.1) + drift_4)))) + (field_3.seed * 0.01));
    float rib = (0.5 + (0.5 * sin(((axis_1 * 64.0) + (t_3 * 0.35)))));
    float soft = exp2(-(pow(((frac((axis_1 * 2.2)) - 0.5) / 0.42), 2.0)));
    float vertical = (0.5 + (0.5 * sin((((p_10.y * 2.3) - (t_3 * 0.2)) + drift_4))));
    float value_2 = clamp(((pow(rib, 3.0) * 0.75) + ((soft * vertical) * 0.3)), 0.0, 1.0);
    const PatternSample patternsample_1 = ConstructPatternSample(value_2, (0.34 + (0.58 * pow(rib, 2.0))), (rib * 0.42), 0.7);
    return patternsample_1;
}

PatternSample pattern_interference(float2 p_11, float t_4, VisualField field_4)
{
    float phase_1 = (t_4 * 0.9);
    float2 a_2 = (float2(-0.42, 0.18) * (1.0 + (0.15 * sin((t_4 * 0.12)))));
    float2 b_2 = float2(0.44, (-0.12 + (0.05 * cos((t_4 * 0.09)))));
    float2 c_3 = float2(0.02, 0.46);
    float wave = ((sin(((length((p_11 - a_2)) * 31.0) - phase_1)) + sin(((length((p_11 - b_2)) * 27.0) - (phase_1 * 0.83)))) + (0.65 * sin(((length((p_11 - c_3)) * 35.0) - (phase_1 * 0.61)))));
    float level = (wave / 2.65);
    float lines = pow(clamp((0.5 + (0.5 * level)), 0.0, 1.0), 7.0);
    float veil = smoothstep(0.2, 0.8, abs(level));
    const PatternSample patternsample_2 = ConstructPatternSample(clamp(((lines * 0.9) + (veil * 0.12)), 0.0, 1.0), (0.2 + (0.65 * lines)), (lines * 0.5), 0.4);
    return patternsample_2;
}

PatternSample pattern_signal_distortion(float2 p_12, float t_5, VisualField field_5)
{
    float rows = (64.0 + (32.0 * field_5.distortion));
    float row = floor((p_12.y * rows));
    float tick_3 = floor((t_5 * 6.0));
    const float _e20 = hash2d(int2(naga_f2i32(row), asint(asuint(naga_f2i32(tick_3)) + asuint(naga_f2i32(field_5.seed)))));
    float energized = smoothstep(0.84, 0.98, _e20);
    float shift_3 = (((_e20 - 0.5) * 0.45) * energized);
    float2 q_2 = (p_12 + float2(shift_3, 0.0));
    float scan = (0.5 + (0.5 * sin((((q_2.y * rows) * 1.4) + (t_5 * 2.0)))));
    const float _e54 = hash2d(int2(naga_f2i32(floor((q_2.x * 16.0))), asint(asuint(naga_f2i32(row)) + asuint(naga_f2i32(field_5.seed)))));
    float blocks = smoothstep(0.55, 0.92, _e54);
    float value_3 = clamp((((scan * 0.55) + ((blocks * 0.55) * energized)) + 0.1), 0.0, 1.0);
    const PatternSample patternsample_3 = ConstructPatternSample(value_3, ((0.25 + (0.55 * energized)) + (0.15 * scan)), (energized * 0.35), 0.25);
    return patternsample_3;
}

PatternSample pattern_optical_caustics(float2 p_13, float t_6, VisualField field_6)
{
    float warp_4 = lerp(0.1, 0.35, field_6.distortion);
    float2 q_3 = (p_13 + (float2(sin(((p_13.y * 3.7) + (t_6 * 0.6))), cos(((p_13.x * 3.2) - (t_6 * 0.5)))) * warp_4));
    float a_3 = sin((((q_3.x * 11.0) + (q_3.y * 8.0)) + (t_6 * 0.4)));
    float b_3 = sin((((q_3.y * 13.0) - (q_3.x * 6.0)) - (t_6 * 0.3)));
    float c_4 = sin((((q_3.x + q_3.y) * 17.0) + (t_6 * 0.2)));
    float ridge_1 = abs(((a_3 * b_3) + (0.3 * c_4)));
    float line_1 = exp2((-(ridge_1) * 7.0));
    float veil_1 = exp2((-(ridge_1) * 1.6));
    const PatternSample patternsample_4 = ConstructPatternSample(clamp(((line_1 * 0.9) + (veil_1 * 0.15)), 0.0, 1.0), smoothstep(0.03, 0.6, (line_1 + (veil_1 * 0.7))), ((line_1 * 0.7) + (veil_1 * 0.1)), 0.6);
    return patternsample_4;
}

PatternSample pattern_light_leak(float2 p_14, float t_7, VisualField field_7)
{
    float2 drift_5 = (float2(sin((t_7 * 0.07)), cos((t_7 * 0.06))) * 0.12);
    float2 axis_2 = float2(0.8411784, -0.5407576);
    float2 side_2 = float2(-(axis_2.y), axis_2.x);
    float along = dot(p_14, axis_2);
    float across = dot(p_14, side_2);
    float bend_1 = ((across - 0.1) + (0.16 * sin(((along * 1.6) + (t_7 * 0.05)))));
    float streak = exp2((-((bend_1 * bend_1)) / 0.075));
    float core = (exp2((-((bend_1 * bend_1)) / 0.012)) * smoothstep(-1.3, 0.5, along));
    float wash = exp2((-((bend_1 * bend_1)) / 0.34));
    const float _e60 = visual_fbm((((p_14 * 2.6) + drift_5) + ((t_7 * 0.03)).xx), int(field_7.octaves));
    float2 warm_1 = (float2(-0.34, 0.24) + drift_5);
    float da = length(((p_14 - warm_1) * float2(0.62, 1.5)));
    float glow_1 = exp2(((-(da) * da) * 3.4));
    float value_4 = clamp((((((core * 1.1) + (streak * 0.62)) + (wash * 0.26)) + (glow_1 * 0.36)) * (0.72 + (0.28 * _e60))), 0.0, 1.0);
    const PatternSample patternsample_5 = ConstructPatternSample(value_4, smoothstep(0.02, 0.38, (((core + (streak * 0.8)) + (wash * 0.6)) + (glow_1 * 0.7))), (((core * 0.85) + (streak * 0.34)) + (glow_1 * 0.18)), 0.35);
    return patternsample_5;
}

float2 pattern_voronoi(float2 p_15)
{
    float d1_ = 8.0;
    float d2_ = 8.0;
    int y = int(-1);
    int x_1 = (int)0;

    float2 base = floor(p_15);
    float2 f = frac(p_15);
    uint2 loop_bound_2 = uint2(4294967295u, 4294967295u);
    bool loop_init_2 = true;
    while(true) {
        if (all(loop_bound_2 == uint2(0u, 0u))) { break; }
        loop_bound_2 -= uint2(loop_bound_2.y == 0u, 1u);
        if (!loop_init_2) {
            int _e43 = y;
            y = asint(asuint(_e43) + asuint(int(1)));
        }
        loop_init_2 = false;
        int _e9 = y;
        if ((_e9 <= int(1))) {
        } else {
            break;
        }
        {
            x_1 = int(-1);
            uint2 loop_bound_3 = uint2(4294967295u, 4294967295u);
            bool loop_init_3 = true;
            while(true) {
                if (all(loop_bound_3 == uint2(0u, 0u))) { break; }
                loop_bound_3 -= uint2(loop_bound_3.y == 0u, 1u);
                if (!loop_init_3) {
                    int _e40 = x_1;
                    x_1 = asint(asuint(_e40) + asuint(int(1)));
                }
                loop_init_3 = false;
                int _e14 = x_1;
                if ((_e14 <= int(1))) {
                } else {
                    break;
                }
                {
                    int _e17 = x_1;
                    int _e19 = y;
                    float2 g = float2(float(_e17), float(_e19));
                    int _e24 = x_1;
                    int _e28 = y;
                    const float2 _e31 = hash2d_vec(int2(asint(asuint(naga_f2i32(base.x)) + asuint(_e24)), asint(asuint(naga_f2i32(base.y)) + asuint(_e28))));
                    float2 r = ((g + _e31) - f);
                    float d_1 = dot(r, r);
                    float _e35 = d1_;
                    if ((d_1 < _e35)) {
                        float _e37 = d1_;
                        d2_ = _e37;
                        d1_ = d_1;
                    } else {
                        float _e38 = d2_;
                        if ((d_1 < _e38)) {
                            d2_ = d_1;
                        }
                    }
                }
            }
        }
    }
    float _e46 = d1_;
    float _e47 = d2_;
    return sqrt(float2(_e46, _e47));
}

PatternSample pattern_gem_smoke(float2 p_16, float t_8, VisualField field_8)
{
    float seed_1 = (field_8.seed * 0.013);
    int octaves_4 = int(field_8.octaves);
    const float _e17 = visual_fbm((((p_16 * 1.7) + float2(seed_1, 0.0)) + ((t_8 * 0.025)).xx), octaves_4);
    const float _e29 = visual_fbm((((p_16 * 1.7) + float2(4.3, (1.7 - seed_1))) - ((t_8 * 0.02)).xx), octaves_4);
    float2 warp_5 = float2(_e17, _e29);
    float2 q_4 = ((p_16 * 1.35) + (warp_5 * lerp(0.6, 1.8, field_8.distortion)));
    const float2 _e48 = pattern_voronoi(((q_4 * 2.4) + float2((t_8 * 0.04), (-(t_8) * 0.03))));
    float crystal = (1.0 - smoothstep(0.02, 0.32, (_e48.y - _e48.x)));
    float facet = exp2(-(pow(((_e48.y - _e48.x) / 0.045), 2.0)));
    float smoke = clamp(((0.5 + (0.5 * ((warp_5.x * 0.72) + (warp_5.y * 0.36)))) + ((_e48.x - 0.5) * 0.5)), 0.0, 1.0);
    float smoke3_ = ((smoke * smoke) * smoke);
    float value_5 = clamp((((crystal * 0.55) + (facet * 0.32)) + (smoothstep(0.25, 0.8, smoke) * 0.42)), 0.0, 1.0);
    const PatternSample patternsample_6 = ConstructPatternSample(value_5, ((smoothstep(0.04, 0.45, ((smoke * 0.8) + (crystal * 0.6))) * 0.85) + (facet * 0.12)), (((crystal * 0.55) + (facet * 0.72)) + (smoke3_ * 0.15)), smoke);
    return patternsample_6;
}

PatternSample pattern_swirl(float2 p_17, float t_9, VisualField field_9)
{
    float radius_4 = length(p_17);
    float angle_1 = (((radius_4 * lerp(1.6, 5.4, field_9.distortion)) + (t_9 * 0.5)) + (field_9.seed * 0.01));
    const float2 _e16 = rotate(p_17, angle_1);
    const float _e25 = visual_fbm(((_e16 * 2.1) + ((t_9 * 0.03)).xx), int(field_9.octaves));
    float bands_1 = (0.5 + (0.5 * sin(((((_e16.x * 9.0) + (_e16.y * 5.5)) + (_e25 * 3.2)) + (t_9 * 0.15)))));
    float arms = pow(bands_1, 3.0);
    float veil_2 = smoothstep(0.15, 0.85, radius_4);
    const PatternSample patternsample_7 = ConstructPatternSample(clamp(((arms * 0.9) + (veil_2 * 0.12)), 0.0, 1.0), smoothstep(0.05, 0.5, arms), ((arms * 0.45) + (_e25 * 0.08)), 0.5);
    return patternsample_7;
}

float pattern_height(float2 p_18, float t_10, VisualField field_10)
{
    float seed_2 = (field_10.seed * 0.011);
    const float _e15 = visual_fbm(((p_18 * 3.1) + float2(seed_2, (-(t_10) * 0.018))), int(field_10.octaves));
    return ((_e15 + (0.18 * sin(((((p_18.x * 5.3) + (p_18.y * 3.7)) + (_e15 * 6.0)) + (t_10 * 0.08))))) + (0.07 * sin((((p_18.x * 11.0) - (p_18.y * 8.3)) + (t_10 * 0.14)))));
}

PatternSample pattern_liquid_metal(float2 p_19, float t_11, VisualField field_11)
{
    const float _e3 = pattern_height(p_19, t_11, field_11);
    float2 _e4 = fwidth(p_19);
    float2 footprint = max(_e4, (1e-5).xx);
    float _e8 = ddx(_e3);
    float nx = (_e8 / footprint.x);
    float _e11 = ddy(_e3);
    float ny = (_e11 / footprint.y);
    float3 normal_6 = normalize(float3((-(nx) * 5.0), (-(ny) * 5.0), 1.0));
    float3 view = normalize(float3((p_19 * 0.5), 1.7));
    float3 reflected_1 = reflect(-(view), normal_6);
    float key = pow(max(dot(reflected_1, float3(-0.3708118, 0.7628129, 0.52973115)), 0.0), 24.0);
    float sheen = pow(max(dot(reflected_1, view), 0.0), 5.0);
    float ripple = (0.5 + (0.5 * sin(((dot(reflected_1.xy, float2(11.0, 7.0)) + (_e3 * 5.0)) + (t_11 * 0.1)))));
    float chrome = (smoothstep(0.58, 1.0, ripple) * 0.55);
    float value_6 = clamp(((((_e3 * 0.72) + (key * 1.15)) + (sheen * 0.35)) + chrome), 0.0, 1.0);
    const PatternSample patternsample_8 = ConstructPatternSample(value_6, (((smoothstep(0.04, 0.62, _e3) * 0.88) + (key * 0.4)) + (chrome * 0.25)), (((key * 1.12) + (sheen * 0.34)) + (chrome * 0.72)), _e3);
    return patternsample_8;
}

PatternSample pattern_sample(uint id, float2 p_20, float t_12, VisualField field_12, AudioModulation audio)
{
    PatternSample sample_ = (PatternSample)0;
    PatternSample sample_1 = (PatternSample)0;
    PatternSample sample_2 = (PatternSample)0;

    if ((id == 0u)) {
        float swell = ((0.1 * audio.bass) + (0.05 * audio.mid));
        const PatternSample _e20 = pattern_thermal_flow((p_20 * float2((1.0 - swell), (1.0 + swell))), t_12, field_12);
        const PatternSample patternsample_9 = _e20;
        return patternsample_9;
    }
    if ((id == 1u)) {
        const PatternSample _e27 = pattern_fluted_glass(p_20, (t_12 + (0.45 * audio.reflection)), field_12);
        const PatternSample patternsample_10 = _e27;
        return patternsample_10;
    }
    if ((id == 2u)) {
        const PatternSample _e38 = pattern_interference(p_20, ((t_12 + (0.3 * audio.bass)) + (0.9 * audio.pulse)), field_12);
        const PatternSample patternsample_11 = _e38;
        return patternsample_11;
    }
    if ((id == 3u)) {
        const PatternSample _e47 = pattern_signal_distortion((p_20 + float2((0.032 * audio.glitch), 0.0)), t_12, field_12);
        const PatternSample patternsample_12 = _e47;
        return patternsample_12;
    }
    if ((id == 4u)) {
        float focus = ((0.09 * audio.mid) + (0.11 * audio.treble));
        const PatternSample _e60 = pattern_optical_caustics(p_20, (t_12 + (2.0 * focus)), field_12);
        const PatternSample patternsample_13 = _e60;
        return patternsample_13;
    }
    if ((id == 5u)) {
        const PatternSample _e63 = pattern_light_leak(p_20, t_12, field_12);
        sample_ = _e63;
        float _e66 = sample_.emission;
        sample_.emission = (_e66 * ((1.0 + (0.22 * audio.light)) + (0.1 * audio.bass)));
        PatternSample _e77 = sample_;
        const PatternSample patternsample_14 = _e77;
        return patternsample_14;
    }
    if ((id == 6u)) {
        float density = ((0.1 * audio.mid) + (0.06 * audio.light));
        const PatternSample _e91 = pattern_gem_smoke(p_20, (t_12 + (0.8 * audio.mid)), field_12);
        sample_1 = _e91;
        float _e94 = sample_1.coverage;
        sample_1.coverage = (_e94 * (1.0 + density));
        PatternSample _e98 = sample_1;
        const PatternSample patternsample_15 = _e98;
        return patternsample_15;
    }
    if ((id == 7u)) {
        float phase_2 = ((0.65 * audio.bass) + (0.5 * audio.mid));
        const PatternSample _e109 = pattern_swirl(p_20, (t_12 + phase_2), field_12);
        const PatternSample patternsample_16 = _e109;
        return patternsample_16;
    }
    const PatternSample _e110 = pattern_liquid_metal(p_20, t_12, field_12);
    sample_2 = _e110;
    float _e113 = sample_2.emission;
    sample_2.emission = (_e113 * ((1.0 + (0.25 * audio.reflection)) + (0.1 * audio.treble)));
    PatternSample _e124 = sample_2;
    const PatternSample patternsample_17 = _e124;
    return patternsample_17;
}

void sample_active_pattern(uint id_1, float2 p_21, float t_13, VisualField field_13, AudioModulation audio_1, inout PatternPair pair)
{
    bool local_2 = (bool)0;
    bool local_3 = (bool)0;

    if (!((id_1 == field_13.pattern_a))) {
        if ((field_13.mix > 0.001)) {
            local_3 = (id_1 == field_13.pattern_b);
        } else {
            local_3 = false;
        }
        bool _e19 = local_3;
        local_2 = _e19;
    } else {
        local_2 = true;
    }
    bool _e21 = local_2;
    if (_e21) {
        const PatternSample _e22 = pattern_sample(id_1, p_21, t_13, field_13, audio_1);
        if ((id_1 == field_13.pattern_a)) {
            pair.first = _e22;
            return;
        } else {
            pair.second = _e22;
            return;
        }
    } else {
        return;
    }
}

PatternSample mix_sample(PatternSample a_1, PatternSample b_1, float progress)
{
    float t_14 = smoothstep(0.0, 1.0, progress);
    const PatternSample patternsample_18 = ConstructPatternSample(lerp(a_1.value, b_1.value, t_14), lerp(a_1.coverage, b_1.coverage, t_14), lerp(a_1.emission, b_1.emission, t_14), lerp(a_1.depth, b_1.depth, t_14));
    return patternsample_18;
}

PatternSample pattern_layer(float2 uv_9, float time_3, VisualField field_14, AudioModulation audio_2)
{
    PatternPair pair_1 = (PatternPair)0;
    PatternSample sample_3 = (PatternSample)0;
    bool local_4 = (bool)0;

    float2 centered = (uv_9 - (0.5).xx);
    const float2 _e8 = rotate(centered, field_14.rotation);
    float2 p_27 = (_e8 * lerp(0.55, 2.2, field_14.scale));
    float t_15 = (((time_3 * field_14.speed) * 1.4) + (field_14.seed * 0.37));
    sample_active_pattern(0u, p_27, t_15, field_14, audio_2, pair_1);
    sample_active_pattern(1u, p_27, t_15, field_14, audio_2, pair_1);
    sample_active_pattern(2u, p_27, t_15, field_14, audio_2, pair_1);
    sample_active_pattern(3u, p_27, t_15, field_14, audio_2, pair_1);
    sample_active_pattern(4u, p_27, t_15, field_14, audio_2, pair_1);
    sample_active_pattern(5u, p_27, t_15, field_14, audio_2, pair_1);
    sample_active_pattern(6u, p_27, t_15, field_14, audio_2, pair_1);
    sample_active_pattern(7u, p_27, t_15, field_14, audio_2, pair_1);
    sample_active_pattern(8u, p_27, t_15, field_14, audio_2, pair_1);
    PatternSample _e33 = pair_1.first;
    sample_3 = _e33;
    if ((field_14.mix > 0.001)) {
        local_4 = (field_14.pattern_a != field_14.pattern_b);
    } else {
        local_4 = false;
    }
    bool _e44 = local_4;
    if (_e44) {
        PatternSample _e45 = sample_3;
        PatternSample _e47 = pair_1.second;
        const PatternSample _e49 = mix_sample(_e45, _e47, field_14.mix);
        sample_3 = _e49;
    }
    float detail = (((field_14.complexity - 0.5) * 0.1) * sin((dot(p_27, float2(16.7, 11.3)) + (t_15 * 0.6))));
    float _e66 = sample_3.value;
    sample_3.value = clamp((_e66 + detail), 0.0, 1.0);
    float _e73 = sample_3.coverage;
    sample_3.coverage = clamp((_e73 + (detail * 0.5)), 0.0, 1.0);
    PatternSample _e80 = sample_3;
    const PatternSample patternsample_19 = _e80;
    return patternsample_19;
}

float3 palette_stop(float3 colors[4], int index_1)
{
    switch(clamp(index_1, int(0), int(3))) {
        case 0: {
            return colors[0];
        }
        case 1: {
            return colors[1];
        }
        case 2: {
            return colors[2];
        }
        default: {
            return colors[3];
        }
    }
}

float3 pattern_color(PatternSample sample_4, PatternPalette palette)
{
    float t_16 = (clamp(sample_4.value, 0.0, 1.0) * 3.0);
    int index_2 = naga_f2i32(floor(t_16));
    float fraction = smoothstep(0.0, 1.0, frac(t_16));
    const float3 _e15 = palette_stop(palette.colors, index_2);
    const float3 _e19 = palette_stop(palette.colors, asint(asuint(index_2) + asuint(int(1))));
    float3 gradient_1 = lerp(_e15, _e19, fraction);
    float depth_gain = lerp(0.82, 1.0, clamp((0.5 + (0.5 * sample_4.depth)), 0.0, 1.0));
    return ((((gradient_1 * sample_4.coverage) * 0.6) * depth_gain) + ((palette.highlight * sample_4.emission) * 0.66));
}

typedef float3 ret_Constructarray4_float3_[4];
ret_Constructarray4_float3_ Constructarray4_float3_(float3 arg0, float3 arg1, float3 arg2, float3 arg3) {
    float3 ret[4] = { arg0, arg1, arg2, arg3 };
    return ret;
}

PatternPalette ConstructPatternPalette(float3 arg0[4], float3 arg1, float3 arg2) {
    PatternPalette ret = (PatternPalette)0;
    ret.colors = arg0;
    ret.highlight = arg1;
    ret.canvas = arg2;
    return ret;
}

float3 pattern_light(float2 uv_10, Atmosphere light_6)
{
    const PatternSample _e5 = pattern_layer(uv_10, light_6.time, light_6.context, light_6.audio);
    const bool _e18 = visual_flag(light_6.context, VISUAL_BLOOM);
    float3 highlight = (_e18 ? (light_6.warm_light * (1.0 + (0.22 * light_6.audio.light))) : (0.0).xxx);
    PatternPalette palette_1 = ConstructPatternPalette(Constructarray4_float3_(light_6.hot, light_6.rose, light_6.blue, light_6.cyan), highlight, light_6.canvas);
    const float3 _e27 = pattern_color(_e5, palette_1);
    return ((_e27 * light_6.context.intensity) * (0.84 + (0.28 * light_6.energy)));
}

float4 preview_shade(ShaderInput input_4, VisualField context_1, Atmosphere light_7, float3 motif)
{
    float3 color = (float3)0;

    color = (light_7.canvas + motif);
    float2 center_5 = (input_4.uv - (0.5).xx);
    const bool _e24 = visual_flag(context_1, VISUAL_VIGNETTE);
    float vignette = (_e24 ? (1.0 - (0.22 * smoothstep(0.28, 0.82, length((center_5 * float2(1.15, 1.35)))))) : 1.0);
    float3 _e27 = color;
    color = (_e27 * vignette);
    const bool _e30 = visual_flag(context_1, VISUAL_GRAIN);
    if (_e30) {
        float3 _e31 = color;
        const float _e37 = film_grain(input_4.frag_coord, input_4.uv, input_4.time, 1.0, 1.0);
        color = (_e31 + (_e37).xxx);
    }
    float3 _e40 = color;
    return float4(_e40, 1.0);
}

float3 junction_caustic(float2 pixel_9, float2 junction_6, Atmosphere light_8)
{
    float2 p_28 = (pixel_9 - junction_6);
    float bend_2 = (((p_28.y + 14.0) - (0.45 * p_28.x)) - ((0.0027 * p_28.x) * p_28.x));
    const float _e23 = light_field(p_28, float2(-29.0, 5.0), float2(134.0, 90.0));
    float warm_ridge = (bend_2 / 12.0);
    float cool_ridge = ((bend_2 - 14.0) / 25.0);
    float warm_2 = (exp2((-(warm_ridge) * warm_ridge)) * smoothstep(-132.0, 30.0, p_28.x));
    float cool_1 = (exp2((-(cool_ridge) * cool_ridge)) * (1.0 - smoothstep(-125.0, 46.0, p_28.x)));
    return ((_e23 * light_8.intensity) * (((0.23 * warm_2) * light_8.hot) + ((0.13 * cool_1) * light_8.cyan)));
}

float3 limit_reading_light(float3 color_1, float2 pixel_10, float4 work_area, float dock_interior)
{
    float3 positive = max(color_1, (0.0).xxx);
    float lightness = dot((positive * positive), float3(0.2126, 0.7152, 0.0722));
    if ((lightness <= READING_LIGHT_KNEE)) {
        return color_1;
    }
    float left = smoothstep(work_area.x, (work_area.x + 8.0), pixel_10.x);
    float right_fade = clamp((0.02 * (work_area.z - work_area.x)), 8.0, 32.0);
    float right = (1.0 - smoothstep((work_area.z - right_fade), (work_area.z + right_fade), pixel_10.x));
    float top_2 = smoothstep(work_area.y, (work_area.y + 18.0), pixel_10.y);
    float bottom = (1.0 - smoothstep(work_area.w, (work_area.w + 14.0), pixel_10.y));
    float strength_1 = ((((left * right) * top_2) * bottom) * (1.0 - dock_interior));
    float excess = (lightness - READING_LIGHT_KNEE);
    float compressed = (READING_LIGHT_KNEE + ((0.012999998 * excess) / (0.012999998 + excess)));
    return (color_1 * lerp(1.0, sqrt((compressed / lightness)), strength_1));
}

float glitch_transmission(float shift_2)
{
    return (1.0 - ((TRACK_GLITCH_SHADE * abs(shift_2)) / TRACK_GLITCH_SHIFT_PX));
}

uint naga_mod(uint lhs, uint rhs) {
    return lhs % (rhs == 0u ? 1u : rhs);
}

float4 shade(ShaderInput input_5)
{
    bool paint_motif = false;
    float2 motif_uv = (float2)0;
    float2 dimensions_1 = (float2)0;
    float2 pixel_11 = (float2)0;
    float2 uv_11 = (float2)0;
    float4 dims_2 = (float4)0;
    float2 junction_7 = (float2)0;
    float influence = (float)0;
    VisualField context_2 = (VisualField)0;
    Atmosphere light_9 = (Atmosphere)0;
    float4 rim_1 = (float4)0;
    float glass_mask = (float)0;
    float dock_grade = (float)0;
    float rail_grade = (float)0;
    float reading_grade_1 = (float)0;
    float glitch = (float)0;
    float2 flutes_1 = (float2)0;
    bool digital_split = (bool)0;
    float3 color_2 = (float3)0;
    float2 caustic_ray = (float2)0;
    float grain = (float)0;
    bool local_5 = (bool)0;
    float2 warp_3 = (0.0).xx;
    bool local_6 = (bool)0;
    float upper_weight_1 = 0.0;
    bool local_7 = (bool)0;
    bool local_8 = (bool)0;
    bool local_9 = (bool)0;
    bool local_10 = (bool)0;
    float2 refraction_offset = (0.0).xx;
    GlassRay ray_1 = (GlassRay)0;
    float3 transmitted = (float3)0;
    bool local_11 = (bool)0;
    bool local_12 = (bool)0;
    bool local_13 = (bool)0;
    bool local_14 = (bool)0;
    bool local_15 = (bool)0;
    bool local_16 = (bool)0;
    float3 motif_1 = (0.0).xxx;
    bool local_17 = (bool)0;

    uint animation = naga_f2u32(input_5.params[1].y);
    uint layer_kind = ((animation >> 5u) & 3u);
    bool preview = (layer_kind == 3u);
    if (preview) {
        const VisualField _e34 = visual_field(input_5, 1.0);
        context_2 = _e34;
        VisualField _e37 = context_2;
        const Atmosphere _e38 = atmosphere_for(input_5, 1.0, 0.0, _e37);
        light_9 = _e38;
        motif_uv = input_5.uv;
    } else {
        float pulse_2 = (float(((animation >> PULSE_SHIFT) & PULSE_MASK)) / 127.0);
        float dock_strength = (float(((animation >> DOCK_SHIFT) & DOCK_MASK)) / 63.0);
        float raster_step = (float((((animation >> RASTER_SHIFT) & RASTER_MASK) + 1u)) / 8.0);
        float raster_scale_1 = ((layer_kind == 1u) ? raster_step : 1.0);
        float4 shape = input_5.params[0];
        uint debug_word = naga_f2u32((shape.w / DEBUG_MODE_STRIDE));
        uint debug_mode = naga_mod(debug_word, STUDIO_SCENE);
        bool studio = (debug_word >= STUDIO_SCENE);
        float2 _e79 = gpui_globals.viewport_size;
        dimensions_1 = (studio ? STUDIO_SIZE : max((_e79 / (max(input_5.scale_factor, 0.0001)).xx), (1.0).xx));
        float raster_dpi = (input_5.scale_factor * raster_scale_1);
        float2 _e96 = dimensions_1;
        pixel_11 = (studio ? (input_5.uv * _e96) : (input_5.position / (raster_scale_1).xx));
        float2 _e99 = pixel_11;
        float2 _e100 = dimensions_1;
        uv_11 = (_e99 / _e100);
        float surface_word = (shape.w - (DEBUG_MODE_STRIDE * float(debug_word)));
        float hero_light = floor((surface_word / HERO_LIGHT_STRIDE));
        dims_2 = float4(shape.xyz, (surface_word - (HERO_LIGHT_STRIDE * hero_light)));
        float packed_surface = floor((input_5.params[1].x / SURFACE_STRIDE));
        float inner_3 = (input_5.params[1].x - (packed_surface * SURFACE_STRIDE));
        float opacity_1 = (float((naga_f2u32(packed_surface) & 63u)) / 63.0);
        float blur = (float(((naga_f2u32(packed_surface) >> 6u) & 63u)) / 63.0);
        float animated_2 = float((animation & 1u));
        int octaves_5 = int(max(1u, min(4u, ((animation >> 2u) & 7u))));
        float _e154 = dims_2.x;
        float _e156 = dims_2.y;
        float _e159 = dimensions_1.y;
        float _e161 = dims_2.x;
        float _e164 = dims_2.z;
        junction_7 = float2((_e154 + _e156), ((_e159 - _e161) - _e164));
        float2 _e167 = pixel_11;
        float2 _e168 = dimensions_1;
        float4 _e169 = dims_2;
        const float _e170 = shell_distance(_e167, _e168, _e169, inner_3);
        float dock_width = input_5.params[1].z;
        float2 _e174 = pixel_11;
        float2 _e175 = dimensions_1;
        float4 _e176 = dims_2;
        const float _e177 = dock_distance(_e174, _e175, _e176, dock_width, inner_3);
        float _e179 = dimensions_1.x;
        float _e181 = dims_2.x;
        float _e185 = junction_7.y;
        float2 right_join_2 = float2(((_e179 - _e181) - dock_width), _e185);
        float surface_distance = min(_e170, _e177);
        float _e188 = ddx(surface_distance);
        float _e189 = ddy(surface_distance);
        float2 slope_2 = float2(_e188, _e189);
        float2 surface_normal = (slope_2 / (max(length(slope_2), 0.001)).xx);
        bool on_joined_edge = (abs(surface_distance) < OPTICAL_EDGE_LIMIT);
        if ((layer_kind == 2u)) {
            local_5 = !(on_joined_edge);
        } else {
            local_5 = false;
        }
        bool _e205 = local_5;
        if (_e205) {
            return (0.0).xxxx;
        }
        float _e209 = junction_7.x;
        float _e211 = dimensions_1.x;
        float content_left = (_e209 / _e211);
        float _e214 = dims_2.x;
        float content_top = (_e214 + TITLEBAR_HEIGHT);
        float _e218 = dimensions_1.x;
        float _e220 = dims_2.x;
        float content_right = ((_e218 - _e220) - dock_width);
        uint exposure_word = naga_f2u32(input_5.params[1].w);
        uint artwork_placement = (exposure_word & 3u);
        float exposure = (float(((exposure_word >> 2u) & 255u)) / 255.0);
        bool hero = (artwork_placement != 0u);
        if (!(hero)) {
            local_6 = (layer_kind != 2u);
        } else {
            local_6 = true;
        }
        bool _e247 = local_6;
        if (_e247) {
            float2 _e248 = uv_11;
            const AudioModulation _e250 = visual_audio(input_5);
            const float2 _e252 = domain_warp(_e248, input_5.time, _e250.mid, octaves_5);
            warp_3 = _e252;
        }
        if (hero) {
            float _e254 = junction_7.x;
            float2 origin = float2(_e254, content_top);
            float _e257 = junction_7.y;
            float2 size_3 = max((float2(content_right, _e257) - origin), (1.0).xx);
            float _e264 = junction_7.x;
            float _e268 = junction_7.x;
            float _e272 = pixel_11.x;
            float feather_left = smoothstep((_e264 - 8.0), (_e268 + 40.0), _e272);
            float _e279 = pixel_11.x;
            float feather_right = (1.0 - smoothstep((content_right - 30.0), (content_right + 12.0), _e279));
            float _e288 = pixel_11.y;
            float feather_top = smoothstep((content_top - 22.0), (content_top + 28.0), _e288);
            float _e291 = junction_7.y;
            float _e295 = junction_7.y;
            float _e299 = pixel_11.y;
            float feather_bottom = (1.0 - smoothstep((_e291 - 74.0), (_e295 - 16.0), _e299));
            float2 _e303 = pixel_11;
            float2 _e305 = warp_3;
            const float _e308 = artwork_influence((_e303 - origin), size_3, _e305, (artwork_placement == PORTRAIT_LIGHT));
            influence = (((((_e308 * feather_left) * feather_right) * feather_top) * feather_bottom) * (hero_light / 255.0));
        }
        float _e321 = pixel_11.y;
        float content_gate = smoothstep((content_top - 8.0), (content_top + 44.0), _e321);
        float _e328 = pixel_11.x;
        float page_right = (1.0 - smoothstep((content_right - 48.0), (content_right + 30.0), _e328));
        float _e333 = junction_7.x;
        float _e337 = junction_7.x;
        float _e341 = pixel_11.x;
        float page_left = smoothstep((_e333 - 22.0), (_e337 + 48.0), _e341);
        float _e344 = junction_7.y;
        float _e348 = junction_7.y;
        float _e352 = pixel_11.y;
        float page_bottom = (1.0 - smoothstep((_e344 - 62.0), (_e348 + 35.0), _e352));
        if (((animation & 16384u) != 0u)) {
            float _e363 = junction_7.x;
            float side_feather = clamp(((content_right - _e363) * 0.1), 48.0, 144.0);
            float _e371 = junction_7.y;
            float top_feather = clamp(((_e371 - content_top) * 0.16), 48.0, 136.0);
            float _e382 = pixel_11.y;
            float palette_top = smoothstep((content_top - 28.0), (content_top + top_feather), _e382);
            float _e385 = junction_7.x;
            float _e388 = junction_7.x;
            float _e391 = pixel_11.x;
            float palette_left = smoothstep((_e385 - 28.0), (_e388 + side_feather), _e391);
            float _e396 = pixel_11.x;
            float palette_right = (1.0 - smoothstep((content_right - side_feather), (content_right + 28.0), _e396));
            upper_weight_1 = (((palette_top * palette_left) * palette_right) * page_bottom);
        }
        float _e408 = pixel_11.y;
        float header_weight_1 = (1.0 - smoothstep((content_top - 4.0), (content_top + 40.0), _e408));
        float _e413 = uv_11.x;
        float _e418 = junction_7.y;
        float _e422 = junction_7.y;
        float _e426 = pixel_11.y;
        float workspace = ((smoothstep(0.52, 0.83, _e413) * (1.0 - smoothstep((_e418 - 135.0), (_e422 - 37.0), _e426))) * content_gate);
        float _e437 = uv_11.x;
        float _e445 = pixel_11.y;
        float _e449 = junction_7.y;
        float _e453 = junction_7.y;
        float _e457 = pixel_11.y;
        float context_coverage = ((smoothstep(max(0.36, (content_left + 0.1)), 0.75, _e437) * smoothstep((content_top - 24.0), (content_top + 66.0), _e445)) * (1.0 - smoothstep((_e449 - 80.0), (_e453 - 14.0), _e457)));
        float _e464 = influence;
        float coverage_3 = (hero ? min(1.0, ((0.22 * context_coverage) + (0.8 * _e464))) : context_coverage);
        float _e478 = junction_7.y;
        float _e482 = pixel_11.y;
        float upper_light = (1.0 - smoothstep((content_top + 64.0), min((content_top + 390.0), max((content_top + 65.0), _e478)), _e482));
        float _e489 = influence;
        reading_grade_1 = ((((content_gate * page_left) * page_right) * page_bottom) * (1.0 - (0.64 * max(_e489, (upper_light * exposure)))));
        float _e501 = dims_2.y;
        rail_grade = (((1.0 - page_left) * page_bottom) * ((_e501 > 0.0) ? 1.0 : 0.0));
        const VisualField _e508 = visual_field(input_5, coverage_3);
        context_2 = _e508;
        float _e509 = upper_weight_1;
        VisualField _e510 = context_2;
        const Atmosphere _e511 = atmosphere_for(input_5, animated_2, _e509, _e510);
        light_9 = _e511;
        float _e513 = light_9.intensity;
        light_9.intensity = (_e513 * (0.83 + (((exposure - LIBRARY_EXPOSURE) * workspace) * 0.78)));
        float _e523 = light_9.intensity;
        float _e524 = influence;
        light_9.intensity = (_e523 * (hero ? (0.54 + (0.22 * _e524)) : 1.0));
        if ((layer_kind != 1u)) {
            if (on_joined_edge) {
                float2 _e534 = pixel_11;
                float2 _e535 = uv_11;
                float2 _e536 = junction_7;
                Atmosphere _e537 = light_9;
                const float4 _e539 = edge_lighting(surface_distance, surface_normal, _e534, _e535, _e536, right_join_2, _e537, input_5.scale_factor, pulse_2);
                rim_1 = _e539;
                float _e543 = pixel_11.y;
                float _e545 = dims_2.x;
                float _e549 = junction_7.y;
                float _e554 = junction_7.y;
                float _e557 = pixel_11.y;
                float dock_span = (smoothstep(72.0, 160.0, (_e543 - _e545)) * (1.0 - smoothstep(((_e549 - inner_3) - 92.0), (_e554 - inner_3), _e557)));
                float _e563 = rim_1.w;
                rim_1.w = (_e563 * (1.0 - ((_e177 < _e170) ? ((0.53 * abs(surface_normal.x)) * dock_span) : 0.0)));
            }
            if ((layer_kind == 2u)) {
                float4 _e577 = rim_1;
                return _e577;
            }
        }
        float upright = ((_e177 < _e170) ? abs(surface_normal.x) : 0.0);
        float falloff = (lerp(0.65, 1.5, upright) / raster_dpi);
        glass_mask = (1.0 - smoothstep(-(falloff), falloff, surface_distance));
        float _e592 = pixel_11.y;
        float _e594 = junction_7.y;
        dock_grade = ((dock_strength * (1.0 - smoothstep(-22.0, 26.0, (_e592 - _e594)))) * (1.0 - smoothstep(-16.0, 4.0, _e177)));
        if (((animation & 2u) != 0u)) {
            VisualField _e614 = context_2;
            const bool _e616 = visual_flag(_e614, VISUAL_GLITCH);
            local_7 = _e616;
        } else {
            local_7 = false;
        }
        bool _e618 = local_7;
        if (_e618) {
            float2 _e619 = pixel_11;
            float2 _e620 = uv_11;
            const float _e622 = track_glitch(_e619, _e620, pulse_2, input_5.scale_factor);
            glitch = _e622;
        }
        if ((animated_2 > 0.0)) {
            float _e629 = light_9.audio.glitch;
            local_8 = (_e629 > 0.0);
        } else {
            local_8 = false;
        }
        bool _e633 = local_8;
        if (_e633) {
            VisualField _e636 = context_2;
            const bool _e638 = visual_flag(_e636, VISUAL_GLITCH);
            local_9 = _e638;
        } else {
            local_9 = false;
        }
        bool _e640 = local_9;
        if (_e640) {
            float2 _e641 = pixel_11;
            float2 _e642 = uv_11;
            float _e645 = light_9.audio.glitch;
            const float _e648 = audio_glitch(_e641, _e642, _e645, input_5.scale_factor, input_5.time);
            float _e649 = glitch;
            glitch = clamp((_e649 + _e648), -8.0, TRACK_GLITCH_SHIFT_PX);
        }
        float _e654 = glitch;
        float2 scanline_shift = float2((_e654 / input_5.scale_factor), 0.0);
        VisualField _e659 = context_2;
        const bool _e661 = visual_flag(_e659, VISUAL_FLUTED);
        if (_e661) {
            float _e664 = glass_mask;
            local_10 = (_e664 > 0.0);
        } else {
            local_10 = false;
        }
        bool _e668 = local_10;
        if (_e668) {
            float2 _e669 = pixel_11;
            float2 _e671 = uv_11;
            float2 _e672 = junction_7;
            VisualField _e673 = context_2;
            const float2 _e674 = fluted_glass((_e669 + scanline_shift), _e671, _e672, _e673);
            float _e687 = light_9.audio.reflection;
            flutes_1 = ((((_e674 * smoothstep(0.0, 12.0, -(_e170))) * content_gate) * lerp(0.58, 1.0, animated_2)) * (1.0 + (0.3 * _e687)));
        }
        float2 _e693 = uv_11;
        float2 _e694 = dimensions_1;
        float2 displaced = (_e693 + (scanline_shift / _e694));
        float _e697 = glitch;
        digital_split = (abs(_e697) > 0.05);
        float _e702 = glitch;
        float2 _e708 = dimensions_1;
        float2 digital_offset = (float2(((TRACK_GLITCH_SPLIT_RATIO * _e702) / input_5.scale_factor), 0.0) / _e708);
        float2 _e710 = warp_3;
        Atmosphere _e711 = light_9;
        const float3 _e712 = atmosphere_sample(displaced, _e710, _e711);
        float2 _e713 = pixel_11;
        float2 _e714 = junction_7;
        const float _e715 = bevel_width(_e713, surface_normal, _e714, right_join_2);
        float2 _e716 = pixel_11;
        float2 _e717 = junction_7;
        const float _e718 = guided_light(_e716, _e717);
        float _e719 = glass_mask;
        if ((_e719 < 1.0)) {
            color_2 = _e712;
            bool _e722 = digital_split;
            if (_e722) {
                float3 _e723 = color_2;
                float2 _e724 = warp_3;
                Atmosphere _e725 = light_9;
                const float3 _e726 = chromatic_edge(_e723, displaced, digital_offset, _e724, _e725);
                color_2 = _e726;
            }
        }
        caustic_ray = displaced;
        float _e730 = glass_mask;
        if ((_e730 > 0.0)) {
            float depth_3 = max(-(surface_distance), 0.0);
            float _e737 = flutes_1.x;
            float2 _e740 = dimensions_1;
            ray_1 = ConstructGlassRay((displaced + (float2(_e737, 0.0) / _e740)), (0.0).xx, (0.0).xx, 0.0);
            VisualField _e750 = context_2;
            const bool _e752 = visual_flag(_e750, VISUAL_REFRACTION);
            if (_e752) {
                float2 _e753 = flutes_1;
                float2 _e754 = dimensions_1;
                const GlassRay _e756 = glass_ray(displaced, surface_normal, depth_3, _e715, _e753, _e754, input_5.scale_factor);
                ray_1 = _e756;
            }
            float2 _e758 = ray_1.center_;
            float2 _e759 = warp_3;
            Atmosphere _e760 = light_9;
            const float3 _e761 = atmosphere_sample(_e758, _e759, _e760);
            transmitted = _e761;
            float _e764 = ray_1.bevel;
            if ((_e764 > 0.06)) {
                VisualField _e769 = context_2;
                const bool _e771 = visual_flag(_e769, VISUAL_DISPERSION);
                local_11 = _e771;
            } else {
                local_11 = false;
            }
            bool disperses = local_11;
            if (!(disperses)) {
                bool _e777 = digital_split;
                local_12 = _e777;
            } else {
                local_12 = true;
            }
            bool _e779 = local_12;
            if (_e779) {
                float2 _e781 = ray_1.dispersion;
                float _e784 = light_9.audio.dispersion;
                float2 dispersion_1 = (_e781 * (1.0 + (0.45 * _e784)));
                float2 offset_3 = ((disperses ? dispersion_1 : (0.0).xx) + digital_offset);
                float3 _e794 = transmitted;
                float2 _e796 = ray_1.center_;
                float2 _e797 = warp_3;
                Atmosphere _e798 = light_9;
                const float3 _e799 = chromatic_edge(_e794, _e796, offset_3, _e797, _e798);
                transmitted = _e799;
            }
            if ((blur > 0.0)) {
                float _e805 = ray_1.bevel;
                if (!((_e805 > 0.07))) {
                    local_14 = (_e718 > 0.26);
                } else {
                    local_14 = true;
                }
                bool _e814 = local_14;
                local_13 = _e814;
            } else {
                local_13 = false;
            }
            bool _e816 = local_13;
            if (_e816) {
                float2 _e818 = ray_1.scatter;
                float2 spread_1 = (_e818 * (1.0 + ((16.0 * blur) * blur)));
                float2 _e826 = ray_1.center_;
                float2 _e828 = warp_3;
                Atmosphere _e829 = light_9;
                const float3 _e830 = atmosphere_sample((_e826 + spread_1), _e828, _e829);
                float2 _e832 = ray_1.center_;
                float2 _e834 = warp_3;
                Atmosphere _e835 = light_9;
                const float3 _e836 = atmosphere_sample((_e832 - spread_1), _e834, _e835);
                float3 diffuse = (_e830 + _e836);
                float3 _e838 = transmitted;
                float _e842 = ray_1.bevel;
                transmitted = lerp(_e838, (diffuse * 0.5), ((0.18 + (0.27 * _e842)) * min(1.0, (2.0 * blur))));
            }
            float3 _e853 = transmitted;
            Atmosphere _e854 = light_9;
            float _e855 = dock_grade;
            const float3 _e856 = glass_tint(_e853, depth_3, _e715, surface_normal, _e718, _e854, _e855, header_weight_1, opacity_1);
            float3 _e857 = color_2;
            float _e858 = glass_mask;
            color_2 = lerp(_e857, _e856, _e858);
            float2 _e861 = ray_1.center_;
            float _e862 = glass_mask;
            caustic_ray = lerp(displaced, _e861, _e862);
            float2 _e864 = caustic_ray;
            float2 _e866 = dimensions_1;
            refraction_offset = ((_e864 - displaced) * _e866);
        }
        if ((debug_mode != 0u)) {
            float _e870 = glass_mask;
            float2 _e871 = uv_11;
            float2 _e872 = refraction_offset;
            float4 _e873 = rim_1;
            const float3 _e874 = inspect_surface(debug_mode, surface_distance, surface_normal, _e870, _e871, _e872, _e873);
            return float4(_e874, 1.0);
        }
        float feather = clamp((inner_3 * 1.6), 40.0, 100.0);
        float feather_band = (1.0 - smoothstep(0.0, feather, max(surface_distance, 0.0)));
        if ((feather_band > 0.0)) {
            float _e892 = glass_mask;
            local_15 = (_e892 < 0.999);
        } else {
            local_15 = false;
        }
        bool _e896 = local_15;
        if (_e896) {
            Atmosphere _e898 = light_9;
            float _e899 = dock_grade;
            const float3 _e900 = glass_tint(_e712, 0.0, _e715, surface_normal, _e718, _e898, _e899, header_weight_1, opacity_1);
            float3 _e901 = color_2;
            float _e902 = glass_mask;
            color_2 = lerp(_e901, _e900, ((feather_band * (1.0 - _e902)) * 0.72));
        }
        VisualField _e909 = context_2;
        const bool _e911 = visual_flag(_e909, VISUAL_GRAIN);
        if (_e911) {
            float2 _e913 = uv_11;
            float _e915 = light_9.time;
            const float _e916 = film_grain(input_5.frag_coord, _e913, _e915, animated_2, raster_scale_1);
            float _e919 = light_9.audio.light;
            grain = (_e916 * (1.0 + (0.08 * _e919)));
        }
        float _e927 = light_9.context.coverage;
        if ((_e927 > 0.0)) {
            float _e934 = light_9.context.intensity;
            local_16 = (_e934 > 0.0);
        } else {
            local_16 = false;
        }
        bool _e938 = local_16;
        paint_motif = _e938;
        bool _e939 = paint_motif;
        if (_e939) {
            float2 _e940 = caustic_ray;
            float _e941 = influence;
            float2 _e944 = warp_3;
            motif_uv = (_e940 + ((0.32 * _e941) * _e944));
        }
    }
    if (!(preview)) {
        bool _e953 = paint_motif;
        local_17 = _e953;
    } else {
        local_17 = true;
    }
    bool _e955 = local_17;
    if (_e955) {
        float2 _e956 = motif_uv;
        Atmosphere _e957 = light_9;
        const float3 _e958 = pattern_light(_e956, _e957);
        motif_1 = _e958;
    }
    if (preview) {
        VisualField _e959 = context_2;
        Atmosphere _e960 = light_9;
        float3 _e961 = motif_1;
        const float4 _e962 = preview_shade(input_5, _e959, _e960, _e961);
        return _e962;
    }
    bool _e963 = paint_motif;
    if (_e963) {
        float _e964 = dock_grade;
        float _e969 = reading_grade_1;
        float reading = ((1.0 - (0.82 * _e964)) * (1.0 - (0.37 * _e969)));
        float3 _e975 = color_2;
        float _e978 = light_9.context.coverage;
        float3 _e984 = motif_1;
        float _e985 = glass_mask;
        float3 tinted = ((_e975 * (1.0 - (0.2 * _e978))) + ((_e984 * lerp(1.02, 0.76, _e985)) * reading));
        float3 _e992 = color_2;
        float _e995 = light_9.context.coverage;
        color_2 = lerp(_e992, tinted, (_e995 * 0.92));
    }
    float3 _e1000 = light_9.hot;
    float3 _e1004 = light_9.rose;
    float _e1009 = context_2.intensity;
    float _e1011 = influence;
    float _e1013 = dock_grade;
    float _e1018 = light_9.energy;
    float3 spill = ((((((0.06 * _e1000) + (0.027 * _e1004)) * _e1009) * _e1011) * (1.0 - _e1013)) * (0.92 + (0.14 * _e1018)));
    float3 _e1024 = color_2;
    color_2 = (_e1024 + spill);
    float2 _e1026 = caustic_ray;
    float2 _e1027 = dimensions_1;
    float2 _e1029 = junction_7;
    Atmosphere _e1030 = light_9;
    const float3 _e1031 = junction_caustic((_e1026 * _e1027), _e1029, _e1030);
    float3 _e1032 = color_2;
    color_2 = (_e1032 + (0.68 * _e1031));
    float3 _e1036 = color_2;
    float3 _e1037 = color_2;
    float3 _e1039 = light_9.canvas;
    float _e1042 = flutes_1.y;
    float3 focused = (_e1036 + ((_e1037 - _e1039) * (0.24 * _e1042)));
    float _e1047 = dock_grade;
    float _e1050 = rail_grade;
    float neutral_chrome = max((_e1047 * 0.78), (_e1050 * 0.74));
    float3 ambient = lerp(focused, (dot(focused, float3(0.2126, 0.7152, 0.0722))).xxx, 0.26);
    float _e1063 = reading_grade_1;
    float3 subdued = lerp(lerp(ambient, NEUTRAL_CANVAS, (0.16 + (0.32 * _e1063))), GLASS_TINT, neutral_chrome);
    float2 _e1071 = uv_11;
    VisualField _e1087 = context_2;
    const bool _e1089 = visual_flag(_e1087, VISUAL_VIGNETTE);
    float vignette_1 = (_e1089 ? (1.0 - (0.3 * smoothstep(0.3, 0.92, length(((_e1071 - (0.5).xx) * float2(1.05, 1.15)))))) : 1.0);
    float _e1093 = dims_2.x;
    float _e1095 = dims_2.x;
    float _e1097 = dimensions_1.x;
    float _e1099 = dims_2.x;
    float _e1102 = junction_7.y;
    float4 work_area_1 = float4(_e1093, _e1095, (_e1097 - _e1099), _e1102);
    float _e1105 = grain;
    float2 _e1108 = pixel_11;
    float _e1109 = dock_grade;
    const float3 _e1110 = limit_reading_light(((subdued * vignette_1) + (_e1105).xxx), _e1108, work_area_1, _e1109);
    float4 _e1111 = rim_1;
    float _e1114 = rim_1.w;
    float3 composited = lerp(_e1110, _e1111.xyz, _e1114);
    bool _e1116 = digital_split;
    if (_e1116) {
        float _e1117 = glitch;
        const float _e1118 = glitch_transmission(_e1117);
        return float4((composited * _e1118), 1.0);
    }
    return float4(composited, 1.0);
}

VertexOutput_gpui_shader_vertex gpui_shader_vertex(uint vertex_id : SV_VertexID, uint instance_id : SV_InstanceID)
{
    GpuiShaderVarying out_ = (GpuiShaderVarying)0;

    const GpuiShaderInstance _e2 = gpui_load_shader_instance((_NagaConstants.first_instance + instance_id));
    float2 low_2 = max(_e2.bounds_origin, _e2.mask_origin);
    float2 high_2 = max(min((_e2.bounds_origin + _e2.bounds_size), (_e2.mask_origin + _e2.mask_size)), low_2);
    float2 unit = float2(float(((_NagaConstants.first_vertex + vertex_id) & 1u)), (0.5 * float(((_NagaConstants.first_vertex + vertex_id) & 2u))));
    float2 position_2 = lerp(low_2, high_2, unit);
    float2 _e26 = gpui_globals.viewport_size;
    float2 device = (((position_2 / _e26) * float2(2.0, -2.0)) + float2(-1.0, 1.0));
    out_.position = float4(device, 0.0, 1.0);
    out_.instance = (_NagaConstants.first_instance + instance_id);
    GpuiShaderVarying _e42 = out_;
    const GpuiShaderVarying gpuishadervarying = _e42;
    const VertexOutput_gpui_shader_vertex gpuishadervarying_1 = { gpuishadervarying.instance, gpuishadervarying.position };
    return gpuishadervarying_1;
}

float4 gpui_shader_fragment(FragmentInput_gpui_shader_fragment fragmentinput_gpui_shader_fragment) : SV_Target0
{
    GpuiShaderVarying fragment = { fragmentinput_gpui_shader_fragment.position_1, fragmentinput_gpui_shader_fragment.instance_1 };
    ShaderInput input = (ShaderInput)0;

    const GpuiShaderInstance _e2 = gpui_load_shader_instance(fragment.instance);
    float scale_2 = max(_e2.scale_factor, 0.0001);
    float2 device_position = (fragment.position.xy - _e2.bounds_origin);
    float2 half_size_1 = (_e2.bounds_size * 0.5);
    const float _e15 = sd_rounded_rect((device_position - half_size_1), half_size_1, _e2.corner_radii);
    input.position = (device_position / (scale_2).xx);
    input.size = (_e2.bounds_size / (scale_2).xx);
    input.uv = (device_position / max(_e2.bounds_size, (0.0001).xx));
    input.device_position = device_position;
    input.device_size = _e2.bounds_size;
    input.frag_coord = fragment.position.xy;
    input.scale_factor = scale_2;
    input.time = _e2.time;
    input.distance_ = (_e15 / scale_2);
    input.corner_radii = (_e2.corner_radii / (scale_2).xxxx);
    input.params = _e2.params;
    input.colors = _e2.colors;
    ShaderInput _e49 = input;
    const float4 _e50 = shade(_e49);
    float alpha_1 = ((saturate(_e50.w) * saturate((0.5 - _e15))) * _e2.opacity);
    uint _e61 = gpui_globals.premultiplied_alpha;
    float multiplier = ((_e61 != 0u) ? alpha_1 : 1.0);
    return float4((saturate(_e50.xyz) * multiplier), alpha_1);
}
