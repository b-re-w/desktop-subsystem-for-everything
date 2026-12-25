// Runs a compute, a vertex and a fragment function of a Metal library on the host's Vulkan and compares
// every number and every pixel with what the functions are to give, worked out here.
//
//   scene <library>                       everything works
//   scene <library> calls                 how often each Vulkan function that can fail is called
//   scene <library> fail <function> <n>   the n-th call of that function fails
//   scene <library> refuse <function>     a pipeline of a function that is not in the library, and other
//                                         things an app may ask for that there are not
//
// Exit codes: 0 every result is right, 10 a failure was reported as an error, 1 a wrong result, or none.

#include <indium/command-buffer.private.hpp>
#include <indium/device.private.hpp>
#include <indium/dynamic-vk.hpp>
#include <indium/indium.hpp>

#include <atomic>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <fstream>
#include <functional>
#include <iterator>
#include <map>
#include <memory>
#include <mutex>
#include <stdexcept>
#include <string>
#include <thread>
#include <type_traits>
#include <vector>

#ifdef _WIN32
#include <windows.h>
#include <dbghelp.h>

// Linux keeps a core of a crash; here the crash says itself where it was.
static LONG WINAPI sayWhere(EXCEPTION_POINTERS* exception) {
    fflush(stdout);
    fprintf(stderr, "scene: exception %08lx at %p\n", exception->ExceptionRecord->ExceptionCode, exception->ExceptionRecord->ExceptionAddress);
    // a library that is gone is known only by what Windows keeps of the last ones it unloaded
    struct Unloaded {
        char* base;
        SIZE_T size;
        ULONG sequence;
        ULONG time;
        ULONG checksum;
        WCHAR name[32];
        ULONG version[2];
    };
    const auto trace = reinterpret_cast<Unloaded*(NTAPI*)()>(GetProcAddress(GetModuleHandleA("ntdll.dll"), "RtlGetUnloadEventTrace"));
    const auto* unloaded = trace ? trace() : nullptr;
    for (int i = 0; unloaded && i < 16; ++i) {
        const auto into = static_cast<char*>(exception->ExceptionRecord->ExceptionAddress) - unloaded[i].base;
        if (unloaded[i].base && into >= 0 && static_cast<SIZE_T>(into) < unloaded[i].size) {
            fprintf(stderr, "  in %.32ls+0x%zx, which was unloaded\n", unloaded[i].name, static_cast<size_t>(into));
        }
    }
    const HANDLE process = GetCurrentProcess();
    SymSetOptions(SYMOPT_LOAD_LINES | SYMOPT_UNDNAME);
    SymInitialize(process, nullptr, TRUE);
    CONTEXT context = *exception->ContextRecord;
    STACKFRAME64 frame {};
    frame.AddrPC.Mode = frame.AddrFrame.Mode = frame.AddrStack.Mode = AddrModeFlat;
#ifdef _M_ARM64
    const DWORD machine = IMAGE_FILE_MACHINE_ARM64;
    frame.AddrPC.Offset = context.Pc;
    frame.AddrFrame.Offset = context.Fp;
    frame.AddrStack.Offset = context.Sp;
#else
    const DWORD machine = IMAGE_FILE_MACHINE_AMD64;
    frame.AddrPC.Offset = context.Rip;
    frame.AddrFrame.Offset = context.Rbp;
    frame.AddrStack.Offset = context.Rsp;
#endif
    for (int i = 0; i < 40; ++i) {
        if (!StackWalk64(machine, process, GetCurrentThread(), &frame, &context, nullptr, SymFunctionTableAccess64, SymGetModuleBase64, nullptr) || !frame.AddrPC.Offset) {
            break;
        }
        IMAGEHLP_MODULE64 module {};
        module.SizeOfStruct = sizeof(module);
        SymGetModuleInfo64(process, frame.AddrPC.Offset, &module);
        alignas(SYMBOL_INFO) char space[sizeof(SYMBOL_INFO) + 256] {};
        auto* symbol = reinterpret_cast<SYMBOL_INFO*>(space);
        symbol->SizeOfStruct = sizeof(SYMBOL_INFO);
        symbol->MaxNameLen = 255;
        DWORD64 into = 0;
        SymFromAddr(process, frame.AddrPC.Offset, &into, symbol);
        IMAGEHLP_LINE64 line {};
        line.SizeOfStruct = sizeof(line);
        DWORD column = 0;
        SymGetLineFromAddr64(process, frame.AddrPC.Offset, &column, &line);
        fprintf(stderr, "  %s!%s+0x%llx %s:%lu\n", module.ModuleName, symbol->Name, static_cast<unsigned long long>(into), line.FileName ? line.FileName : "", line.LineNumber);
    }
    fflush(stderr);
    TerminateProcess(process, 3);
    return EXCEPTION_EXECUTE_HANDLER;
}
#endif

// ---- the Vulkan calls that can fail, with one of them failing

namespace {

std::mutex callsMutex;
std::map<std::string, unsigned> calls;
std::string failingFunction;
unsigned failingCall = 0;

bool fails(const char* name) {
    std::scoped_lock lock(callsMutex);
    const auto count = ++calls[name];
    if (failingFunction != name || count != failingCall) {
        return false;
    }
    fprintf(stderr, "scene: call %u of %s fails\n", count, name);
    return true;
}

template<typename Tag, typename Function>
struct Hook;

template<typename Tag, typename Result, typename... Args>
struct Hook<Tag, Result(VKAPI_PTR*)(Args...)> {
    static inline Result(VKAPI_PTR* real)(Args...) = nullptr;

    static VKAPI_ATTR Result VKAPI_CALL call(Args... args) {
        if constexpr (std::is_same_v<Result, VkResult>) {
            if (fails(Tag::name)) {
                return VK_ERROR_OUT_OF_DEVICE_MEMORY;
            }
        }
        return real(args...);
    }

    static PFN_vkVoidFunction install(PFN_vkVoidFunction function) {
        real = reinterpret_cast<decltype(real)>(function);
        return reinterpret_cast<PFN_vkVoidFunction>(&call);
    }
};

std::map<std::string, PFN_vkVoidFunction (*)(PFN_vkVoidFunction)>& hooks() {
    static std::map<std::string, PFN_vkVoidFunction (*)(PFN_vkVoidFunction)> table;
    return table;
}

#define HOOK(_name) \
    struct Tag_##_name { static constexpr const char* name = #_name; };
INDIUM_DYNAMICVK_FUNCTION_FOREACH(HOOK)
#undef HOOK

PFN_vkGetInstanceProcAddr realGetInstanceProcAddr = nullptr;

VKAPI_ATTR PFN_vkVoidFunction VKAPI_CALL getInstanceProcAddr(VkInstance instance, const char* name) {
    auto function = realGetInstanceProcAddr(instance, name);
    auto hook = hooks().find(name);
    return function && hook != hooks().end() ? hook->second(function) : function;
}

void hookVulkan() {
#define HOOK(_name) hooks()[#_name] = &Hook<Tag_##_name, PFN_##_name>::install;
    INDIUM_DYNAMICVK_FUNCTION_FOREACH(HOOK)
#undef HOOK
    realGetInstanceProcAddr = Indium::DynamicVK::vkGetInstanceProcAddr;
    Indium::DynamicVK::vkGetInstanceProcAddr = getInstanceProcAddr;
}

// ---- the scene

struct WrongResult: std::runtime_error {
    using std::runtime_error::runtime_error;
};

template<typename T>
std::shared_ptr<T> made(std::shared_ptr<T> object, const char* what) {
    if (!object) {
        throw std::runtime_error(std::string("there is no ") + what);
    }
    return object;
}

void finish(const std::shared_ptr<Indium::CommandBuffer>& commandBuffer) {
    commandBuffer->commit();
    commandBuffer->waitUntilCompleted();
    if (auto error = std::dynamic_pointer_cast<Indium::PrivateCommandBuffer>(commandBuffer)->error()) {
        throw std::runtime_error("the command buffer has error " + std::to_string(static_cast<int>(error->code)) + ", VkResult " + std::to_string(error->vkResult));
    }
}

void compute(Indium::Device& device, Indium::Library& library, Indium::CommandQueue& queue) {
    constexpr uint32_t count = 100;
    const uint32_t factor = 7;
    std::vector<uint32_t> in(count);
    for (uint32_t i = 0; i < count; ++i) {
        in[i] = i * i + 3;
    }
    auto function = made(library.newFunction("scale"), "function scale");
    auto pipeline = made(device.newComputePipelineState(function), "compute pipeline");
    auto input = made(device.newBuffer(in.data(), count * sizeof(uint32_t), Indium::ResourceOptions::StorageModeShared), "buffer");
    auto output = made(device.newBuffer(count * sizeof(uint32_t), Indium::ResourceOptions::StorageModeManaged), "buffer");

    auto commandBuffer = queue.commandBuffer();
    auto encoder = commandBuffer->computeCommandEncoder();
    encoder->setComputePipelineState(pipeline);
    encoder->setBuffer(input, 0, 0);
    encoder->setBuffer(output, 0, 1);
    encoder->setBytes(&factor, sizeof(factor), 2);
    // the last threadgroup is smaller than the others
    encoder->dispatchThreads({ count, 1, 1 }, { 16, 1, 1 });
    encoder->endEncoding();
    auto blit = commandBuffer->blitCommandEncoder();
    blit->synchronize(output);
    blit->endEncoding();
    finish(commandBuffer);

    const auto* out = static_cast<const uint32_t*>(output->contents());
    for (uint32_t i = 0; i < count; ++i) {
        if (out[i] != in[i] * factor + i) {
            throw WrongResult("scale gives " + std::to_string(out[i]) + " for " + std::to_string(i) + ", not " + std::to_string(in[i] * factor + i));
        }
    }
}

constexpr size_t side = 64;
constexpr size_t texels = 4;

void texelAt(size_t x, size_t y, uint8_t* rgba) {
    rgba[0] = static_cast<uint8_t>(x * 60 + 10);
    rgba[1] = static_cast<uint8_t>(y * 60 + 10);
    rgba[2] = static_cast<uint8_t>((x ^ y) * 40 + 20);
    rgba[3] = 255;
}

// The left half of the target shows the image, darker in green; the right half keeps the clear colour.
void render(Indium::Device& device, Indium::Library& library, Indium::CommandQueue& queue) {
    Indium::RenderPipelineDescriptor pipelineDescriptor {};
    pipelineDescriptor.vertexFunction = made(library.newFunction("corner"), "function corner");
    pipelineDescriptor.fragmentFunction = made(library.newFunction("paint"), "function paint");
    Indium::RenderPipelineColorAttachmentDescriptor attachment {};
    attachment.pixelFormat = Indium::PixelFormat::RGBA8Unorm;
    pipelineDescriptor.colorAttachments.push_back(attachment);
    auto pipeline = made(device.newRenderPipelineState(pipelineDescriptor), "render pipeline");

    std::vector<uint8_t> imageBytes(texels * texels * 4);
    for (size_t y = 0; y < texels; ++y) {
        for (size_t x = 0; x < texels; ++x) {
            texelAt(x, y, &imageBytes[(y * texels + x) * 4]);
        }
    }
    auto image = made(device.newTexture(Indium::TextureDescriptor::texture2DDescriptor(Indium::PixelFormat::RGBA8Unorm, texels, texels, false)), "texture");
    image->replaceRegion(Indium::Region::make2D(0, 0, texels, texels), 0, imageBytes.data(), texels * 4);
    auto nearest = made(device.newSamplerState(Indium::SamplerDescriptor {}), "sampler");

    auto targetDescriptor = Indium::TextureDescriptor::texture2DDescriptor(Indium::PixelFormat::RGBA8Unorm, side, side, false);
    targetDescriptor.usage = Indium::TextureUsage::RenderTarget;
    auto target = made(device.newTexture(targetDescriptor), "texture");

    // x and y with y upwards, then the place in the image with y downwards
    const float corners[6][4] = {
        { -1, 1, 0, 0 }, { 0, 1, 1, 0 }, { -1, -1, 0, 1 },
        { 0, 1, 1, 0 }, { 0, -1, 1, 1 }, { -1, -1, 0, 1 },
    };
    const float tint[4] = { 1, 0.5f, 1, 1 };
    auto vertices = made(device.newBuffer(corners, sizeof(corners), Indium::ResourceOptions::StorageModeShared), "buffer");

    Indium::RenderPassDescriptor pass {};
    Indium::RenderPassColorAttachmentDescriptor color {};
    color.texture = target;
    color.loadAction = Indium::LoadAction::Clear;
    color.storeAction = Indium::StoreAction::Store;
    color.clearColor = Indium::ClearColor(0, 0, 1, 1);
    pass.colorAttachments.push_back(color);

    auto commandBuffer = queue.commandBuffer();
    auto encoder = commandBuffer->renderCommandEncoder(pass);
    encoder->setRenderPipelineState(pipeline);
    encoder->setVertexBuffer(vertices, 0, 0);
    encoder->setFragmentTexture(image, 0);
    encoder->setFragmentSamplerState(nearest, 0);
    encoder->setFragmentBytes(tint, sizeof(tint), 0);
    encoder->drawPrimitives(Indium::PrimitiveType::Triangle, 0, 6);
    encoder->endEncoding();
    finish(commandBuffer);

    std::vector<uint8_t> pixels(side * side * 4);
    target->getBytes(Indium::Region::make2D(0, 0, side, side), 0, pixels.data(), side * 4);
    for (size_t y = 0; y < side; ++y) {
        for (size_t x = 0; x < side; ++x) {
            uint8_t expected[4] = { 0, 0, 255, 255 };
            if (x < side / 2) {
                texelAt(x * texels / (side / 2), y * texels / side, expected);
                expected[1] /= 2;
            }
            const uint8_t* got = &pixels[(y * side + x) * 4];
            for (size_t i = 0; i < 4; ++i) {
                if (std::abs(got[i] - expected[i]) > 1) {
                    char text[160];
                    snprintf(text, sizeof(text), "pixel %zu,%zu is %u %u %u %u, not %u %u %u %u", x, y, got[0], got[1], got[2], got[3], expected[0], expected[1], expected[2], expected[3]);
                    throw WrongResult(text);
                }
            }
        }
    }
}

void scene(const std::shared_ptr<Indium::Device>& device, const std::vector<char>& bytes) {
    auto library = made(device->newLibrary(bytes.data(), bytes.size()), "library");
    auto queue = made(device->newCommandQueue(), "command queue");
    compute(*device, *library, *queue);
    render(*device, *library, *queue);
}

// ---- what an app may ask for that there is not

bool refuses(const char* what, const std::function<bool()>& ask) {
    bool made = false;
    try {
        made = ask();
    } catch (const std::exception& e) {
        printf("%s: %s\n", what, e.what());
        return true;
    }
    printf("%s: %s\n", what, made ? "MADE" : "none is made");
    return !made;
}

int refusals(const std::shared_ptr<Indium::Device>& device, const std::vector<char>& bytes, const char* missing) {
    auto library = made(device->newLibrary(bytes.data(), bytes.size()), "library");
    auto queue = made(device->newCommandQueue(), "command queue");
    bool good = refuses("a function that is not in the library", [&] { return library->newFunction(missing) != nullptr; });
    good &= refuses("a library that is not one", [&] { return device->newLibrary("not a library", 13) != nullptr; });
    good &= refuses("a compute pipeline of no function", [&] { return device->newComputePipelineState(nullptr) != nullptr; });
    good &= refuses("a compute pipeline of a vertex function", [&] { return device->newComputePipelineState(library->newFunction("corner")) != nullptr; });
    good &= refuses("a render pipeline of no function", [&] { return device->newRenderPipelineState({}) != nullptr; });
    good &= refuses("a compute pipeline with stage input", [&] {
        Indium::ComputePipelineDescriptor descriptor {};
        descriptor.computeFunction = library->newFunction("scale");
        descriptor.stageInputDescriptor.emplace();
        return device->newComputePipelineState(descriptor, Indium::PipelineOption::None, nullptr) != nullptr;
    });
    good &= refuses("a private buffer with bytes", [&] { return device->newBuffer("four", 4, Indium::ResourceOptions::StorageModePrivate) != nullptr; });
    good &= refuses("a buffer larger than any memory", [&] { return device->newBuffer(size_t(1) << 60, Indium::ResourceOptions::StorageModePrivate) != nullptr; });
    good &= refuses("a texture larger than any", [&] {
        return device->newTexture(Indium::TextureDescriptor::texture2DDescriptor(Indium::PixelFormat::RGBA8Unorm, 1 << 24, 1 << 24, false)) != nullptr;
    });
    good &= refuses("a handler after the commit", [&] {
        auto commandBuffer = queue->commandBuffer();
        commandBuffer->commit();
        commandBuffer->waitUntilCompleted();
        commandBuffer->addCompletedHandler([](std::shared_ptr<Indium::CommandBuffer>) {});
        return true;
    });
    // and none of it did any harm
    scene(device, bytes);
    return good ? 0 : 1;
}

int run(const std::shared_ptr<Indium::Device>& device, const std::vector<char>& bytes, const std::string& mode, const char* missing) {
    if (mode == "refuse") {
        return refusals(device, bytes, missing);
    }
    try {
        scene(device, bytes);
        return 0;
    } catch (const WrongResult&) {
        throw;
    } catch (const std::exception& e) {
        if (mode != "fail") {
            throw;
        }
        printf("reported: %s\n", e.what());
    }
    // a call that failed for its caller only leaves the device good for the next one
    if (!std::dynamic_pointer_cast<Indium::PrivateDevice>(device)->deviceLost()) {
        scene(device, bytes);
        printf("and the same works afterwards\n");
    }
    return 10;
}

}

int main(int argc, char** argv) {
    if (argc < 2) {
        fprintf(stderr, "usage: scene <library> [calls | fail <function> <n> | refuse <function>]\n");
        return 2;
    }
#ifdef _WIN32
    SetUnhandledExceptionFilter(sayWhere);
#endif
    std::ifstream file(argv[1], std::ios::binary);
    std::vector<char> bytes((std::istreambuf_iterator<char>(file)), std::istreambuf_iterator<char>());
    const std::string mode = argc > 2 ? argv[2] : "";

    Indium::init(nullptr, 0, getenv("DSG_METAL_VALIDATION") != nullptr);
    auto device = Indium::createSystemDefaultDevice();
    if (!device) {
        fprintf(stderr, "there is no Vulkan device\n");
        return 2;
    }
    printf("device: %s\n", device->name().c_str());
    if (mode == "cache") {
        // what the driver itself gives for an empty cache
        auto vk = std::dynamic_pointer_cast<Indium::PrivateDevice>(device)->device();
        VkPipelineCacheCreateInfo info {};
        info.sType = VK_STRUCTURE_TYPE_PIPELINE_CACHE_CREATE_INFO;
        VkPipelineCache cache = VK_NULL_HANDLE;
        size_t size = 0;
        const int made = Indium::DynamicVK::vkCreatePipelineCache(vk, &info, nullptr, &cache);
        const int asked = Indium::DynamicVK::vkGetPipelineCacheData(vk, cache, &size, nullptr);
        std::vector<char> data(size + 1);
        size_t got = size;
        const int given = Indium::DynamicVK::vkGetPipelineCacheData(vk, cache, &got, data.data());
        printf("pipeline cache: made %d, asked %d for %zu bytes, given %d with %zu bytes\n", made, asked, size, given, got);
    }
    if (mode == "calls" || mode == "fail") {
        hookVulkan();
        if (mode == "fail" && argc > 4) {
            failingFunction = argv[3];
            failingCall = static_cast<unsigned>(std::atoi(argv[4]));
        }
    }

    std::atomic<bool> running { true };
    std::thread events([&]() {
        while (running) {
            device->pollEvents(100000000);
        }
    });

    int result = 1;
    try {
        result = run(device, bytes, mode, argc > 3 ? argv[3] : "");
    } catch (const std::exception& e) {
        fprintf(stderr, "scene: %s\n", e.what());
    }

    running = false;
    device->wakeupEventLoop();
    events.join();
    device.reset();
    Indium::finit();

    if (mode == "calls") {
        std::scoped_lock lock(callsMutex);
        for (const auto& [name, count]: calls) {
            printf("calls %s %u\n", name.c_str(), count);
        }
    }
    return result;
}
