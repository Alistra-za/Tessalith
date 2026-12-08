// Positive controls for tools/ispc-asm-audit.py: one export per instruction class, compiled with the same flags as
// the audited source. Each reads varying inputs through pointers and stores its result, so nothing folds away.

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

export void ctl_cvt64(uniform double da[], uniform int64 out[], uniform int n)
{
    foreach (i = 0 ... n)
        out[i] = (int64)da[i];
}

export void ctl_fdiv(uniform float a[], uniform float b[], uniform double da[], uniform double db[], uniform float out[],
    uniform double dout[], uniform int n)
{
    foreach (i = 0 ... n)
    {
        out[i] = a[i] / b[i];
        dout[i] = da[i] / db[i];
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
