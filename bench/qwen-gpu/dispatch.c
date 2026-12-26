// CBMC harness for the C and C++ launch wrappers. From this folder run
// cbmc dispatch.c vector.c --unsigned-overflow-check --bounds-check --pointer-check
// cbmc dispatch.c vector.cpp --unsigned-overflow-check --bounds-check --pointer-check
// -DUNBOUNDED_LENGTH deliberately removes the model's 8,000,000-element limit.
#include <assert.h>

static unsigned calls;
static unsigned groups;
void run(unsigned n);

// No GPU is assumed. The stub records how the WebGPU runtime would be called.
void launch(const char *shader, unsigned len, unsigned count) {
    assert(shader != 0 && len > 0);
    assert(shader[0] && shader[len - 1] && shader[len] == 0);
    ++calls;
    groups = count;
}

int main(void) {
    unsigned n;
    __CPROVER_havoc_object(&n);
#ifndef UNBOUNDED_LENGTH
    __CPROVER_assume(n <= 8000000u);
#endif
    run(n);
    assert(calls == (n != 0));
    // Independently specify coverage and minimality in wider arithmetic.
    assert(256ull * groups >= n);
    if (groups) assert(256ull * (groups - 1) < n);
    return 0;
}
