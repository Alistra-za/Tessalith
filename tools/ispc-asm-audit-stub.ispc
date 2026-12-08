// Positive controls for tools/ispc-asm-audit.py: one export per instruction form, compiled with the same flags as
// the audited source. Each reads its inputs through pointers or parameters and returns or stores its result, so
// nothing folds away. The tool's CONTROLS table names the class each export must hit (or, for ctl_cvt32, must not).

export void ctl_fma(uniform float a[], uniform float b[], uniform float c[], uniform double da[], uniform double db[],
    uniform double dc[], uniform float out[], uniform double dout[], uniform int n)
{
    foreach (i = 0 ... n)
    {
        out[i] = a[i] * b[i] + c[i];
        dout[i] = da[i] * db[i] - dc[i];
    }
}

export void ctl_rcp(uniform float a[], uniform double da[], uniform float out[], uniform double dout[], uniform int n)
{
    foreach (i = 0 ... n)
    {
        out[i] = rcp(a[i]) + rsqrt(a[i]);
        dout[i] = rcp(da[i]) + rsqrt(da[i]);
    }
}

export void ctl_cvt64_sd(uniform double da[], uniform int64 out[], uniform int n)
{
    foreach (i = 0 ... n)
        out[i] = (int64)da[i];
}

export void ctl_cvt64_ss(uniform float a[], uniform int64 out[], uniform int n)
{
    foreach (i = 0 ... n)
        out[i] = (int64)a[i];
}

export void ctl_cvt64_usd(uniform double da[], uniform uint64 out[], uniform int n)
{
    foreach (i = 0 ... n)
        out[i] = (uint64)da[i];
}

export void ctl_cvt64_uss(uniform float a[], uniform uint64 out[], uniform int n)
{
    foreach (i = 0 ... n)
        out[i] = (uint64)a[i];
}

// Uniform casts: the scalar forms, including AVX-512's vcvttsd2usi and vcvttss2usi.
export uniform int64 ctl_cvt64_scalar(uniform double d, uniform float f)
{
    return (uniform int64)d + (uniform int64)f + (uniform int64)((uniform uint64)d) + (uniform int64)((uniform uint64)f);
}

// Negative control: 32-bit results are not cvt64.
export void ctl_cvt32(uniform float a[], uniform double da[], uniform int32 out[], uniform int32 dout[], uniform int n)
{
    foreach (i = 0 ... n)
    {
        out[i] = (int32)a[i];
        dout[i] = (int32)da[i];
    }
}

// `/=` compiles to a division under --opt=fast-math, where `a / b` compiles to rcp plus Newton steps
// (kernel.ispc's block_quant has `proj /= div`).
export void ctl_fdiv(uniform float a[], uniform float b[], uniform double da[], uniform double db[], uniform float out[],
    uniform double dout[], uniform int n)
{
    foreach (i = 0 ... n)
    {
        float x = a[i];
        x /= b[i];
        out[i] = x;
        double y = da[i];
        y /= db[i];
        dout[i] = y;
    }
}

export void ctl_sqrt(uniform float a[], uniform double da[], uniform float out[], uniform double dout[], uniform int n)
{
    foreach (i = 0 ... n)
    {
        out[i] = sqrt(a[i]);
        dout[i] = sqrt(da[i]);
    }
}

export void ctl_idiv(uniform int a[], uniform int b[], uniform int out[], uniform int n)
{
    foreach (i = 0 ... n)
        out[i] = a[i] / b[i];
}
