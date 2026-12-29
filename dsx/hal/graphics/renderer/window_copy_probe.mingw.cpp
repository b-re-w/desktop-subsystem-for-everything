// Copyright 2026 The DSX Authors
// SPDX-License-Identifier: Apache-2.0
//
// Says which of the ways a frame can be copied into a window's texture this computer's Vulkan driver
// survives, and what Direct3D 12 says of one it does not. It copies as dsx_gfx_display.mingw.cpp
// does, from an image whose memory is shared into a Direct3D 11 texture a window would have, and
// then with one thing done another way each time.
//
// Dozen on WARP loses its device by the renderer's copy, and a device is lost for the whole
// process, so each way has a process of its own: this program runs itself with the way's name.
// It ends with 0 when it could ask, whatever the answers are: they are for whoever reads them.

#ifndef NOMINMAX
#define NOMINMAX
#endif
#ifndef VK_NO_PROTOTYPES
#define VK_NO_PROTOTYPES
#endif
#ifndef VK_USE_PLATFORM_WIN32_KHR
#define VK_USE_PLATFORM_WIN32_KHR
#endif
#include <windows.h>

#include <d3d11_1.h>
#include <d3d12.h>
#include <d3d12sdklayers.h>
#include <dxgi1_6.h>
#include <vulkan/vulkan.h>
#include <wrl/client.h>

#include <cstdint>
#include <cstdio>
#include <cstring>
#include <string>
#include <vector>

using Microsoft::WRL::ComPtr;

namespace {

constexpr uint32_t kWidth = 500, kHeight = 500, kAbove = 31;

// How one way differs from the renderer's.
struct Way {
    const char* name;
    const char* what;
    bool clear = true;
    bool copies = true;
    // vkCmdCopyImage in place of vkCmdBlitImage.
    bool plain_copy = false;
    // The texture is given back to Direct3D by a transfer to the external queue family.
    bool release = true;
    // The texture may be used by several queues at once, which Direct3D 12 takes for a texture
    // without layouts.
    bool concurrent = false;
    // The texture is of the GPU that Vulkan draws on, not of the first monitor's.
    bool own_adapter = false;
    // Vulkan's own image in place of a Direct3D 11 texture.
    bool own_target = false;
    bool shared_source = true;
};

std::vector<Way> ways() {
    std::vector<Way> all;
    auto add = [&](const char* name, const char* what) -> Way& {
        all.push_back(Way{name, what});
        return all.back();
    };
    add("renderer", "as the renderer copies");
    add("own-target", "into an image of Vulkan's own").own_target = true;
    add("own-adapter", "into a texture of the GPU that draws").own_adapter = true;
    add("no-clear", "without clearing the texture").clear = false;
    add("clear-only", "the clear alone").copies = false;
    {
        Way& way = add("barriers-only", "the barriers alone");
        way.clear = way.copies = false;
    }
    add("plain-copy", "with a copy and not a blit").plain_copy = true;
    {
        Way& way = add("plain-copy-no-clear", "with a copy, without the clear");
        way.plain_copy = true;
        way.clear = false;
    }
    add("no-release", "without giving the texture back to Direct3D").release = false;
    add("concurrent", "into a texture several queues may use").concurrent = true;
    {
        Way& way = add("concurrent-plain-copy", "the same with a copy");
        way.concurrent = way.plain_copy = true;
    }
    add("own-source", "from an image whose memory is not shared").shared_source = false;
    return all;
}

int fail(const char* what, long long code) {
    std::printf("could not ask: %s (%lld, 0x%08llx)\n", what, code,
                static_cast<unsigned long long>(code) & 0xffffffffull);
    return 2;
}

// Everything Direct3D 12 says of the device that `luid` names. The process has one device for each
// GPU, so it is the one the driver draws with.
void say_removal(ID3D12Device* device) {
    if (!device) return;
    const HRESULT why = device->GetDeviceRemovedReason();
    std::printf("  the device: %s (0x%08lx)\n", SUCCEEDED(why) ? "still there" : "removed",
                static_cast<unsigned long>(why));
    ComPtr<ID3D12InfoQueue> messages;
    if (SUCCEEDED(device->QueryInterface(IID_PPV_ARGS(&messages)))) {
        const UINT64 count = messages->GetNumStoredMessages();
        for (UINT64 i = 0; i < count && i < 12; ++i) {
            SIZE_T length = 0;
            messages->GetMessage(i, nullptr, &length);
            std::vector<char> room(length);
            auto* message = reinterpret_cast<D3D12_MESSAGE*>(room.data());
            if (length && SUCCEEDED(messages->GetMessage(i, message, &length))) {
                std::printf("  Direct3D 12 (%d, %d): %s\n", int(message->Severity), int(message->ID),
                            message->pDescription);
            }
        }
    }
    ComPtr<ID3D12DeviceRemovedExtendedData> data;
    if (FAILED(why) && SUCCEEDED(device->QueryInterface(IID_PPV_ARGS(&data)))) {
        D3D12_DRED_AUTO_BREADCRUMBS_OUTPUT crumbs = {};
        if (SUCCEEDED(data->GetAutoBreadcrumbsOutput(&crumbs))) {
            for (auto* node = crumbs.pHeadAutoBreadcrumbNode; node; node = node->pNext) {
                const UINT32 done = node->pLastBreadcrumbValue ? *node->pLastBreadcrumbValue : 0;
                if (done == node->BreadcrumbCount) continue;
                std::printf("  the commands stopped at %u of %u:", done, node->BreadcrumbCount);
                for (UINT32 i = 0; i < node->BreadcrumbCount && i < 32; ++i) {
                    std::printf("%s%d", i == done ? " >" : " ", int(node->pCommandHistory[i]));
                }
                std::printf("\n");
            }
        }
        D3D12_DRED_PAGE_FAULT_OUTPUT fault = {};
        if (SUCCEEDED(data->GetPageFaultAllocationOutput(&fault))) {
            std::printf("  a page fault at 0x%llx\n",
                        static_cast<unsigned long long>(fault.PageFaultVA));
        }
    }
}

// Asks for the records before any device is made.
bool ask_for_records() {
    ComPtr<ID3D12DeviceRemovedExtendedDataSettings> records;
    if (SUCCEEDED(D3D12GetDebugInterface(IID_PPV_ARGS(&records)))) {
        records->SetAutoBreadcrumbsEnablement(D3D12_DRED_ENABLEMENT_FORCED_ON);
        records->SetPageFaultEnablement(D3D12_DRED_ENABLEMENT_FORCED_ON);
    }
    ComPtr<ID3D12Debug> debug;
    if (FAILED(D3D12GetDebugInterface(IID_PPV_ARGS(&debug)))) return false;
    debug->EnableDebugLayer();
    return true;
}

LUID luid_of(IDXGIAdapter1* adapter) {
    DXGI_ADAPTER_DESC1 about = {};
    adapter->GetDesc1(&about);
    return about.AdapterLuid;
}

// The adapter that has the first monitor, as the window manager makes its textures on.
ComPtr<IDXGIAdapter1> monitors_adapter(IDXGIFactory4* factory) {
    ComPtr<IDXGIAdapter1> adapter;
    for (UINT i = 0; factory->EnumAdapters1(i, &adapter) == S_OK; ++i) {
        ComPtr<IDXGIOutput> output;
        if (adapter->EnumOutputs(0, &output) == S_OK) return adapter;
        adapter.Reset();
    }
    return nullptr;
}

int ask(const Way& way) {
    const bool messages = ask_for_records();
    HMODULE loader = LoadLibraryW(L"vulkan-1.dll");
    if (!loader) return fail("there is no Vulkan loader", GetLastError());
    auto get = reinterpret_cast<PFN_vkGetInstanceProcAddr>(
        reinterpret_cast<void*>(GetProcAddress(loader, "vkGetInstanceProcAddr")));
    VkInstance instance = VK_NULL_HANDLE;
#define OF_INSTANCE(name) auto name = reinterpret_cast<PFN_##name>(get(instance, #name))
    OF_INSTANCE(vkCreateInstance);
    VkApplicationInfo about = {VK_STRUCTURE_TYPE_APPLICATION_INFO};
    about.apiVersion = VK_API_VERSION_1_1;
    VkInstanceCreateInfo instance_info = {VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO};
    instance_info.pApplicationInfo = &about;
    VkResult result = vkCreateInstance(&instance_info, nullptr, &instance);
    if (result != VK_SUCCESS) return fail("vkCreateInstance", result);
    OF_INSTANCE(vkEnumeratePhysicalDevices);
    OF_INSTANCE(vkGetPhysicalDeviceProperties2);
    OF_INSTANCE(vkGetPhysicalDeviceQueueFamilyProperties);
    OF_INSTANCE(vkGetPhysicalDeviceMemoryProperties);
    OF_INSTANCE(vkCreateDevice);
    OF_INSTANCE(vkGetDeviceProcAddr);

    uint32_t count = 1;
    VkPhysicalDevice gpu = VK_NULL_HANDLE;
    result = vkEnumeratePhysicalDevices(instance, &count, &gpu);
    if (count == 0 || result < 0) return fail("no Vulkan device", result);
    VkPhysicalDeviceIDProperties id = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_ID_PROPERTIES};
    VkPhysicalDeviceProperties2 properties = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2, &id};
    vkGetPhysicalDeviceProperties2(gpu, &properties);
    LUID drawing = {};
    if (id.deviceLUIDValid) std::memcpy(&drawing, id.deviceLUID, sizeof(drawing));

    uint32_t family_count = 0;
    vkGetPhysicalDeviceQueueFamilyProperties(gpu, &family_count, nullptr);
    std::vector<VkQueueFamilyProperties> family_list(family_count);
    vkGetPhysicalDeviceQueueFamilyProperties(gpu, &family_count, family_list.data());
    uint32_t family = 0;
    while (family < family_count && !(family_list[family].queueFlags & VK_QUEUE_GRAPHICS_BIT)) ++family;
    if (family == family_count) return fail("no queue that draws", family_count);
    if (way.concurrent && family_count < 2) return fail("the driver has one queue family", 1);

    const float priority = 1;
    VkDeviceQueueCreateInfo queue_info = {VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO};
    queue_info.queueFamilyIndex = family;
    queue_info.queueCount = 1;
    queue_info.pQueuePriorities = &priority;
    const char* extension = VK_KHR_EXTERNAL_MEMORY_WIN32_EXTENSION_NAME;
    VkDeviceCreateInfo device_info = {VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO};
    device_info.queueCreateInfoCount = 1;
    device_info.pQueueCreateInfos = &queue_info;
    device_info.enabledExtensionCount = 1;
    device_info.ppEnabledExtensionNames = &extension;
    VkDevice device = VK_NULL_HANDLE;
    result = vkCreateDevice(gpu, &device_info, nullptr, &device);
    if (result != VK_SUCCESS) return fail("vkCreateDevice", result);
#define OF_DEVICE(name) auto name = reinterpret_cast<PFN_##name>(vkGetDeviceProcAddr(device, #name))
    OF_DEVICE(vkGetDeviceQueue);
    OF_DEVICE(vkCreateImage);
    OF_DEVICE(vkGetImageMemoryRequirements);
    OF_DEVICE(vkGetMemoryWin32HandlePropertiesKHR);
    OF_DEVICE(vkAllocateMemory);
    OF_DEVICE(vkBindImageMemory);
    OF_DEVICE(vkCreateCommandPool);
    OF_DEVICE(vkAllocateCommandBuffers);
    OF_DEVICE(vkBeginCommandBuffer);
    OF_DEVICE(vkEndCommandBuffer);
    OF_DEVICE(vkCmdPipelineBarrier);
    OF_DEVICE(vkCmdClearColorImage);
    OF_DEVICE(vkCmdBlitImage);
    OF_DEVICE(vkCmdCopyImage);
    OF_DEVICE(vkCreateFence);
    OF_DEVICE(vkQueueSubmit);
    OF_DEVICE(vkWaitForFences);

    ComPtr<IDXGIFactory4> factory;
    HRESULT hr = CreateDXGIFactory1(IID_PPV_ARGS(&factory));
    if (FAILED(hr)) return fail("CreateDXGIFactory1", hr);
    ComPtr<IDXGIAdapter1> drawer;
    factory->EnumAdapterByLuid(drawing, IID_PPV_ARGS(&drawer));
    ComPtr<ID3D12Device> own;
    if (drawer) D3D12CreateDevice(drawer.Get(), D3D_FEATURE_LEVEL_11_0, IID_PPV_ARGS(&own));
    ComPtr<IDXGIAdapter1> texture_adapter = way.own_adapter ? drawer : monitors_adapter(factory.Get());
    if (!texture_adapter) texture_adapter = drawer;
    if (!texture_adapter) return fail("no adapter for the texture", 0);
    const LUID textures = luid_of(texture_adapter.Get());
    std::printf("  %s draws on GPU %08lx:%08lx, the texture is of %08lx:%08lx, Direct3D 12's "
                "messages are %s\n",
                properties.properties.deviceName, static_cast<unsigned long>(drawing.HighPart),
                drawing.LowPart, static_cast<unsigned long>(textures.HighPart), textures.LowPart,
                messages ? "on" : "not to be had");

    VkPhysicalDeviceMemoryProperties memories = {};
    vkGetPhysicalDeviceMemoryProperties(gpu, &memories);
    const uint32_t families[2] = {0, 1};
    auto make_image = [&](uint32_t height, VkImageUsageFlags usage, bool concurrent,
                          VkExternalMemoryHandleTypeFlags shared, VkImage* image) {
        VkExternalMemoryImageCreateInfo external = {
            VK_STRUCTURE_TYPE_EXTERNAL_MEMORY_IMAGE_CREATE_INFO};
        external.handleTypes = shared;
        VkImageCreateInfo info = {VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO};
        info.pNext = shared ? &external : nullptr;
        info.imageType = VK_IMAGE_TYPE_2D;
        info.format = VK_FORMAT_R8G8B8A8_UNORM;
        info.extent = {kWidth, height, 1};
        info.mipLevels = info.arrayLayers = 1;
        info.samples = VK_SAMPLE_COUNT_1_BIT;
        info.tiling = VK_IMAGE_TILING_OPTIMAL;
        info.usage = usage;
        if (concurrent) {
            info.sharingMode = VK_SHARING_MODE_CONCURRENT;
            info.queueFamilyIndexCount = 2;
            info.pQueueFamilyIndices = families;
        }
        return vkCreateImage(device, &info, nullptr, image);
    };
    // Memory of `image`'s own, of the first type it takes that no program maps.
    auto give_memory = [&](VkImage image, const void* next, uint32_t allowed) {
        VkMemoryRequirements needs = {};
        vkGetImageMemoryRequirements(device, image, &needs);
        uint32_t type = 0;
        const uint32_t types = needs.memoryTypeBits & allowed;
        while (type < memories.memoryTypeCount && !(types & (1u << type))) ++type;
        if (type == memories.memoryTypeCount) return VK_ERROR_FEATURE_NOT_PRESENT;
        VkMemoryDedicatedAllocateInfo dedicated = {VK_STRUCTURE_TYPE_MEMORY_DEDICATED_ALLOCATE_INFO,
                                                   next, image};
        VkMemoryAllocateInfo info = {VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, &dedicated, needs.size,
                                     type};
        VkDeviceMemory memory = VK_NULL_HANDLE;
        const VkResult made = vkAllocateMemory(device, &info, nullptr, &memory);
        return made == VK_SUCCESS ? vkBindImageMemory(device, image, memory, 0) : made;
    };

    VkImage source = VK_NULL_HANDLE;
    const VkExternalMemoryHandleTypeFlags opaque =
        way.shared_source ? VK_EXTERNAL_MEMORY_HANDLE_TYPE_OPAQUE_WIN32_BIT : 0;
    result = make_image(kHeight,
                        VK_IMAGE_USAGE_TRANSFER_SRC_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT |
                            VK_IMAGE_USAGE_SAMPLED_BIT | VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT |
                            VK_IMAGE_USAGE_INPUT_ATTACHMENT_BIT,
                        false, opaque, &source);
    if (result != VK_SUCCESS) return fail("the image that is copied", result);
    VkExportMemoryAllocateInfo exported = {VK_STRUCTURE_TYPE_EXPORT_MEMORY_ALLOCATE_INFO, nullptr,
                                           opaque};
    result = give_memory(source, way.shared_source ? &exported : nullptr, ~0u);
    if (result != VK_SUCCESS) return fail("the memory of the image that is copied", result);

    // The window's texture, as the window manager makes it (gpu.mingw.rs).
    ComPtr<ID3D11Device> d3d11;
    ComPtr<ID3D11DeviceContext> context;
    ComPtr<ID3D11Texture2D> texture;
    HANDLE handle = nullptr;
    VkImage target = VK_NULL_HANDLE;
    const VkImageUsageFlags target_usage =
        VK_IMAGE_USAGE_TRANSFER_DST_BIT | VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT;
    if (way.own_target) {
        result = make_image(kHeight + kAbove, target_usage, false, 0, &target);
        if (result == VK_SUCCESS) result = give_memory(target, nullptr, ~0u);
        if (result != VK_SUCCESS) return fail("Vulkan's own target", result);
    } else {
        hr = D3D11CreateDevice(texture_adapter.Get(), D3D_DRIVER_TYPE_UNKNOWN, nullptr,
                               D3D11_CREATE_DEVICE_BGRA_SUPPORT, nullptr, 0, D3D11_SDK_VERSION, &d3d11,
                               nullptr, &context);
        if (FAILED(hr)) return fail("D3D11CreateDevice", hr);
        D3D11_TEXTURE2D_DESC about_texture = {};
        about_texture.Width = kWidth;
        about_texture.Height = kHeight + kAbove;
        about_texture.MipLevels = about_texture.ArraySize = 1;
        about_texture.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
        about_texture.SampleDesc.Count = 1;
        about_texture.BindFlags = D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE;
        about_texture.MiscFlags = D3D11_RESOURCE_MISC_SHARED | D3D11_RESOURCE_MISC_SHARED_NTHANDLE;
        hr = d3d11->CreateTexture2D(&about_texture, nullptr, &texture);
        if (FAILED(hr)) return fail("the window's texture", hr);
        ComPtr<IDXGIResource1> resource;
        texture.As(&resource);
        hr = resource->CreateSharedHandle(
            nullptr, DXGI_SHARED_RESOURCE_READ | DXGI_SHARED_RESOURCE_WRITE, nullptr, &handle);
        if (FAILED(hr)) return fail("the texture's handle", hr);
        if (own) {
            // What Direct3D 12 takes the texture for: its flags say whether it has layouts.
            ComPtr<ID3D12Resource> opened;
            if (SUCCEEDED(own->OpenSharedHandle(handle, IID_PPV_ARGS(&opened)))) {
                const D3D12_RESOURCE_DESC seen = opened->GetDesc();
                std::printf("  Direct3D 12 opens it: %llux%u, format %d, layout %d, flags 0x%x\n",
                            static_cast<unsigned long long>(seen.Width), seen.Height,
                            int(seen.Format), int(seen.Layout), unsigned(seen.Flags));
            } else {
                std::printf("  Direct3D 12 does not open it on the GPU that draws\n");
            }
        }
        const VkExternalMemoryHandleTypeFlagBits type = VK_EXTERNAL_MEMORY_HANDLE_TYPE_D3D11_TEXTURE_BIT;
        result = make_image(kHeight + kAbove, target_usage, way.concurrent, type, &target);
        if (result != VK_SUCCESS) return fail("the texture's image", result);
        VkMemoryWin32HandlePropertiesKHR takes = {VK_STRUCTURE_TYPE_MEMORY_WIN32_HANDLE_PROPERTIES_KHR};
        result = vkGetMemoryWin32HandlePropertiesKHR(device, type, handle, &takes);
        if (result != VK_SUCCESS) return fail("Vulkan does not take the handle", result);
        VkImportMemoryWin32HandleInfoKHR import = {
            VK_STRUCTURE_TYPE_IMPORT_MEMORY_WIN32_HANDLE_INFO_KHR, nullptr, type, handle};
        result = give_memory(target, &import, takes.memoryTypeBits);
        if (result != VK_SUCCESS) return fail("the driver refuses the texture", result);
    }

    VkQueue queue = VK_NULL_HANDLE;
    vkGetDeviceQueue(device, family, 0, &queue);
    VkCommandPoolCreateInfo pool_info = {VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO};
    pool_info.queueFamilyIndex = family;
    VkCommandPool pool = VK_NULL_HANDLE;
    vkCreateCommandPool(device, &pool_info, nullptr, &pool);
    // The picture first, by itself: a loss after it is the copy's.
    for (int step = 0; step < 2; ++step) {
        VkCommandBufferAllocateInfo buffer_info = {VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO,
                                                   nullptr, pool, VK_COMMAND_BUFFER_LEVEL_PRIMARY, 1};
        VkCommandBuffer commands = VK_NULL_HANDLE;
        vkAllocateCommandBuffers(device, &buffer_info, &commands);
        VkCommandBufferBeginInfo begin = {VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO, nullptr,
                                          VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT};
        vkBeginCommandBuffer(commands, &begin);
        const VkImageSubresourceRange whole = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1};
        const VkPipelineStageFlags all = VK_PIPELINE_STAGE_ALL_COMMANDS_BIT;
        const VkPipelineStageFlags transfer = VK_PIPELINE_STAGE_TRANSFER_BIT;
        auto barrier = [&](VkImage image, VkAccessFlags before, VkAccessFlags after, VkImageLayout from,
                           VkImageLayout to, bool give_back, VkPipelineStageFlags first,
                           VkPipelineStageFlags then) {
            VkImageMemoryBarrier one = {VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER};
            one.srcAccessMask = before;
            one.dstAccessMask = after;
            one.oldLayout = from;
            one.newLayout = to;
            one.srcQueueFamilyIndex = give_back ? family : VK_QUEUE_FAMILY_IGNORED;
            one.dstQueueFamilyIndex = give_back ? VK_QUEUE_FAMILY_EXTERNAL : VK_QUEUE_FAMILY_IGNORED;
            one.image = image;
            one.subresourceRange = whole;
            vkCmdPipelineBarrier(commands, first, then, 0, 0, nullptr, 0, nullptr, 1, &one);
        };
        const VkAccessFlags any = VK_ACCESS_MEMORY_READ_BIT | VK_ACCESS_MEMORY_WRITE_BIT;
        if (step == 0) {
            barrier(source, 0, VK_ACCESS_TRANSFER_WRITE_BIT, VK_IMAGE_LAYOUT_UNDEFINED,
                    VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, false, all, transfer);
            const VkClearColorValue gray = {{0.2f, 0.2f, 0.2f, 0.2f}};
            vkCmdClearColorImage(commands, source, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, &gray, 1,
                                 &whole);
            barrier(source, VK_ACCESS_TRANSFER_WRITE_BIT, any, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,
                    VK_IMAGE_LAYOUT_PRESENT_SRC_KHR, false, transfer, all);
        } else {
            const VkImageLayout to = VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL;
            barrier(source, any, VK_ACCESS_TRANSFER_READ_BIT, VK_IMAGE_LAYOUT_PRESENT_SRC_KHR,
                    VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, false, all, transfer);
            barrier(target, 0, VK_ACCESS_TRANSFER_WRITE_BIT, VK_IMAGE_LAYOUT_UNDEFINED, to, false, all,
                    transfer);
            if (way.clear) {
                const VkClearColorValue none = {};
                vkCmdClearColorImage(commands, target, to, &none, 1, &whole);
                VkMemoryBarrier cleared = {VK_STRUCTURE_TYPE_MEMORY_BARRIER, nullptr,
                                           VK_ACCESS_TRANSFER_WRITE_BIT, VK_ACCESS_TRANSFER_WRITE_BIT};
                vkCmdPipelineBarrier(commands, transfer, transfer, 0, 1, &cleared, 0, nullptr, 0,
                                     nullptr);
            }
            const VkImageSubresourceLayers layer = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 0, 1};
            if (way.copies && way.plain_copy) {
                const VkImageCopy region = {layer, {0, 0, 0}, layer, {0, int32_t(kAbove), 0},
                                            {kWidth, kHeight, 1}};
                vkCmdCopyImage(commands, source, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, target, to, 1,
                               &region);
            } else if (way.copies) {
                VkImageBlit region = {};
                region.srcSubresource = region.dstSubresource = layer;
                region.srcOffsets[1] = {int32_t(kWidth), int32_t(kHeight), 1};
                region.dstOffsets[0] = {0, int32_t(kAbove), 0};
                region.dstOffsets[1] = {int32_t(kWidth), int32_t(kHeight + kAbove), 1};
                vkCmdBlitImage(commands, source, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, target, to, 1,
                               &region, VK_FILTER_NEAREST);
            }
            barrier(source, VK_ACCESS_TRANSFER_READ_BIT, any, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,
                    VK_IMAGE_LAYOUT_PRESENT_SRC_KHR, false, transfer, all);
            barrier(source, any, any, VK_IMAGE_LAYOUT_PRESENT_SRC_KHR, VK_IMAGE_LAYOUT_PRESENT_SRC_KHR,
                    true, transfer, all);
            barrier(target, VK_ACCESS_TRANSFER_WRITE_BIT, 0, to, VK_IMAGE_LAYOUT_GENERAL,
                    way.release && !way.own_target && !way.concurrent, transfer, all);
        }
        result = vkEndCommandBuffer(commands);
        if (result != VK_SUCCESS) {
            std::printf("  vkEndCommandBuffer: %d\n", int(result));
            say_removal(own.Get());
            return 1;
        }
        VkFenceCreateInfo fence_info = {VK_STRUCTURE_TYPE_FENCE_CREATE_INFO};
        VkFence fence = VK_NULL_HANDLE;
        vkCreateFence(device, &fence_info, nullptr, &fence);
        VkSubmitInfo submit = {VK_STRUCTURE_TYPE_SUBMIT_INFO};
        submit.commandBufferCount = 1;
        submit.pCommandBuffers = &commands;
        const VkResult submitted = vkQueueSubmit(queue, 1, &submit, fence);
        const VkResult waited =
            submitted == VK_SUCCESS ? vkWaitForFences(device, 1, &fence, VK_TRUE, 10'000'000'000ull)
                                    : submitted;
        if (submitted != VK_SUCCESS || waited != VK_SUCCESS || (own && own->GetDeviceRemovedReason() != S_OK)) {
            std::printf("  %s: vkQueueSubmit %d, vkWaitForFences %d\n",
                        step == 0 ? "the picture itself" : "the copy", int(submitted), int(waited));
            say_removal(own.Get());
            return 1;
        }
    }
    say_removal(own.Get());
    if (!texture || !way.copies) return 0;

    // What the window would show.
    D3D11_TEXTURE2D_DESC read = {};
    texture->GetDesc(&read);
    read.Usage = D3D11_USAGE_STAGING;
    read.BindFlags = read.MiscFlags = 0;
    read.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    ComPtr<ID3D11Texture2D> staging;
    D3D11_MAPPED_SUBRESOURCE mapped = {};
    hr = d3d11->CreateTexture2D(&read, nullptr, &staging);
    if (SUCCEEDED(hr)) {
        context->CopyResource(staging.Get(), texture.Get());
        hr = context->Map(staging.Get(), 0, D3D11_MAP_READ, 0, &mapped);
    }
    if (FAILED(hr)) return fail("reading the window's texture", hr);
    const auto* row = static_cast<const uint8_t*>(mapped.pData) + mapped.RowPitch * (kAbove + 24);
    std::printf("  the window's texture has %02x%02x%02x%02x, and 33333333 was copied\n", row[96],
                row[97], row[98], row[99]);
    return row[96] == 0x33 ? 0 : 3;
}

}  // namespace

int main(int count, char** words) {
    // Lines come out in their order with those of the programs this one starts.
    std::setvbuf(stdout, nullptr, _IONBF, 0);
    const std::vector<Way> all = ways();
    if (count > 1) {
        for (const Way& way : all) {
            if (std::strcmp(way.name, words[1]) == 0) return ask(way);
        }
        return fail("there is no such way", 0);
    }
    char self[MAX_PATH] = {};
    GetModuleFileNameA(nullptr, self, MAX_PATH);
    // One that crashes says so by its end and shows no window about it.
    SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
    std::string answers;
    bool asked = false;
    for (const Way& way : all) {
        std::printf("== %s: %s\n", way.name, way.what);
        std::string line = std::string("\"") + self + "\" " + way.name;
        STARTUPINFOA startup = {sizeof(startup)};
        PROCESS_INFORMATION process = {};
        if (!CreateProcessA(nullptr, line.data(), nullptr, nullptr, TRUE, 0, nullptr, nullptr, &startup,
                            &process)) {
            return fail("CreateProcess", GetLastError());
        }
        DWORD code = 0;
        if (WaitForSingleObject(process.hProcess, 60'000) == WAIT_TIMEOUT) {
            TerminateProcess(process.hProcess, 4);
            WaitForSingleObject(process.hProcess, INFINITE);
        }
        GetExitCodeProcess(process.hProcess, &code);
        CloseHandle(process.hThread);
        CloseHandle(process.hProcess);
        const char* answer = code == 0   ? "works"
                             : code == 1 ? "loses the device"
                             : code == 2 ? "could not be asked"
                             : code == 3 ? "copies another picture"
                             : code == 4 ? "did not end"
                                         : "crashed";
        asked = asked || code != 2;
        char text[160];
        std::snprintf(text, sizeof(text), "  %-22s %s (0x%lx)\n", way.name, answer, code);
        answers += text;
    }
    std::printf("== the ways to copy a frame into a window's texture\n%s", answers.c_str());
    return asked ? 0 : 2;
}
