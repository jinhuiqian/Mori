// Private UTF-8 ABI. The translation process owns both the context and
// the destination. No C++ exception or allocated string crosses the boundary.
#include "voxnexus-mt.h"
#include <algorithm>
#include <cstring>
#include <thread>
#include <cstdint>

#define MORI_EXPORT extern "C" __declspec(dllexport)

MORI_EXPORT void* mori_vox_open_v1(const char* file) noexcept {
    if (!file) return nullptr;
    try {
        auto p = voxnexus_mt_default_params();
        const unsigned cores = std::thread::hardware_concurrency();
        p.n_threads = p.n_threads_batch = std::clamp(cores / 2, 1u, 6u);
        p.n_gpu_layers = 0;
        p.use_mmap = true;
        p.max_input_tokens = 512;
        p.max_output_tokens = 256;
        p.repetition_penalty = 1.0f;
        voxnexus_mt_context* engine = nullptr;
        if (voxnexus_mt_init(file, &p, &engine) == VOXNEXUS_MT_OK) return engine;
    } catch (...) {}
    return nullptr;
}

MORI_EXPORT void mori_vox_close_v1(void* engine) noexcept {
    if (engine) {
        try { voxnexus_mt_free(static_cast<voxnexus_mt_context*>(engine)); } catch (...) {}
    }
}

// Returns UTF-8 byte count, -2 for an overlong segment, -1 on failure.
MORI_EXPORT int32_t mori_vox_translate_v1(void* engine, const char* input, const char* from,
        const char* to, char* output, uint32_t capacity) noexcept {
    if (!engine || !input || !from || !to || !output) return -1;
    voxnexus_mt_result result{};
    int32_t size = -1;
    try {
        const auto status = voxnexus_mt_translate(static_cast<voxnexus_mt_context*>(engine),
                                                   input, from, to, &result);
        if (status == VOXNEXUS_MT_ERROR_INPUT_TOO_LONG || result.truncated) {
            size = -2;
        } else if (status == VOXNEXUS_MT_OK && result.text) {
            const size_t length = std::strlen(result.text);
            if (length > 0 && length <= capacity && length <= INT32_MAX) {
                std::memcpy(output, result.text, length);
                size = static_cast<int32_t>(length);
            }
        }
    } catch (...) { size = -1; }
    voxnexus_mt_result_free(&result);
    return size;
}
