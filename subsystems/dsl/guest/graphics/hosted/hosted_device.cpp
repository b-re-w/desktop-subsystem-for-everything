/*
 * Copyright 2026 The DSX Authors
 * SPDX-License-Identifier: Apache-2.0
 *
 * The buffers the driver shares with other programs of the guest, where there is no virtio-gpu.
 *
 * A picture an app draws is a ColorBuffer of the host's renderer. What the guest's programs hand
 * each other for it is a dma-buf, which only names it: it has one page, and nothing is ever
 * written there. Its inode is the same in every process and never used again while the guest runs,
 * so the ColorBuffer is called by it (dsx_shared_color_buffer.h), and the compositor finds the
 * picture by the descriptor it is handed.
 */

#include <errno.h>
#include <fcntl.h>
#include <linux/udmabuf.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <sys/sysmacros.h>
#include <unistd.h>

#include <memory>

#include "ExtendedRenderControl.h"
#include "GfxStreamConnectionManager.h"
#include "GfxStreamRenderControl.h"
#include "VirtGpu.h"
#include "dsx_shared_color_buffer.h"
#include "util/log.h"

namespace {

// The calls about buffers go over the calling thread's own connection. Null while the renderer
// cannot be reached.
ExtendedRCEncoderContext* renderControl() {
    GfxStreamConnectionManager* mgr = GfxStreamConnectionManager::getThreadLocalInstance(
        renderControlGetTransport(), kCapsetGfxStreamVulkan);
    if (!mgr || renderControlInit(mgr, nullptr) != 0) {
        return nullptr;
    }
    return static_cast<ExtendedRCEncoderContext*>(
        mgr->getEncoder(GFXSTREAM_CONNECTION_RENDER_CONTROL));
}

// The format the ColorBuffer has. The compositor asks for the same one for the same buffer, and
// whoever comes first makes it.
uint32_t glFormat(uint32_t virglFormat) {
    switch (virglFormat) {
        case VIRGL_FORMAT_B8G8R8A8_UNORM:
            return 0x80E1;  // GL_BGRA_EXT
        case VIRGL_FORMAT_R8G8B8A8_UNORM:
            return 0x1908;  // GL_RGBA
        case VIRGL_FORMAT_B5G6R5_UNORM:
            return 0x8D62;  // GL_RGB565
        case VIRGL_FORMAT_R16G16B16A16_FLOAT:
            return 0x881A;  // GL_RGBA16F
        case VIRGL_FORMAT_R10G10B10A2_UNORM:
            return 0x6AF9;  // GL_BGR10_A2_ANGLEX, the host's A2B10G10R10
        case VIRGL_FORMAT_R8_UNORM:
            return 0x8229;  // GL_R8
        default:
            return 0;
    }
}

// A new dma-buf of one page, or -1.
int makeName() {
    const long page = sysconf(_SC_PAGESIZE);
    const int memory = memfd_create("dsl-gpu-buffer", MFD_CLOEXEC | MFD_ALLOW_SEALING);
    if (memory < 0) {
        return -1;
    }
    int name = -1;
    // The device takes only memory that cannot become shorter.
    if (ftruncate(memory, page) == 0 && fcntl(memory, F_ADD_SEALS, F_SEAL_SHRINK) == 0) {
        const int device = open("/dev/udmabuf", O_RDWR | O_CLOEXEC);
        if (device >= 0) {
            struct udmabuf_create create = {};
            create.memfd = memory;
            create.flags = UDMABUF_FLAGS_CLOEXEC;
            create.size = page;
            name = ioctl(device, UDMABUF_CREATE, &create);
            const int error = errno;
            close(device);
            errno = error;
        }
    }
    const int error = errno;
    close(memory);
    errno = error;
    return name;
}

uint32_t handleOf(int name) {
    struct stat about = {};
    if (fstat(name, &about) != 0) {
        return 0;
    }
    return dsx_shared_color_buffer_handle(static_cast<uint32_t>(about.st_ino));
}

// One reference of this process's to a ColorBuffer, with the dma-buf that names it.
class HostedResource : public VirtGpuResource {
   public:
    HostedResource(int name, uint32_t handle, uint64_t size)
        : mName(name), mHandle(handle), mSize(size) {}

    ~HostedResource() override {
        if (ExtendedRCEncoderContext* rcEnc = renderControl()) {
            rcEnc->rcCloseColorBuffer(rcEnc, mHandle);
        }
        close(mName);
    }

    uint32_t getResourceHandle() const override { return mHandle; }
    uint32_t getBlobHandle() const override { return mHandle; }
    uint64_t getSize() const override { return mSize; }
    // The renderer has answered already.
    int wait() override { return 0; }
    VirtGpuResourceMappingPtr createMapping() override { return nullptr; }

    int exportBlob(struct VirtGpuExternalHandle& handle) override {
        handle.osHandle = fcntl(mName, F_DUPFD_CLOEXEC, 0);
        handle.type = kMemHandleDmabuf;
        return handle.osHandle < 0 ? -errno : 0;
    }

    // Nothing is in the guest's memory.
    int transferFromHost(uint32_t, uint32_t, uint32_t, uint32_t) override { return -ENOSYS; }
    int transferToHost(uint32_t, uint32_t, uint32_t, uint32_t) override { return -ENOSYS; }

   private:
    const int mName;
    const uint32_t mHandle;
    const uint64_t mSize;
};

class HostedDevice : public VirtGpuDevice {
   public:
    explicit HostedDevice(enum VirtGpuCapset capset) : VirtGpuDevice(capset) {}

    // No virtio-gpu: whoever asks sends nothing to it.
    int64_t getDeviceHandle() override { return -1; }

    // What the renderer can do comes over the stream.
    struct VirtGpuCaps getCaps() override { return {}; }

    VirtGpuResourcePtr createBlob(const struct VirtGpuCreateBlob&) override { return nullptr; }
    int execBuffer(struct VirtGpuExecBuffer&, const VirtGpuResource*) override { return -ENOSYS; }

    VirtGpuResourcePtr createResource(uint32_t width, uint32_t height, uint32_t, uint32_t size,
                                      uint32_t virglFormat, uint32_t target, uint32_t) override {
        const uint32_t format = target == PIPE_TEXTURE_2D ? glFormat(virglFormat) : 0;
        if (!format) {
            return nullptr;
        }
        ExtendedRCEncoderContext* rcEnc = renderControl();
        if (!rcEnc) {
            return nullptr;
        }
        const int name = makeName();
        if (name < 0) {
            mesa_loge("no dma-buf can be made for a buffer: %s", strerror(errno));
            return nullptr;
        }
        const uint32_t handle = handleOf(name);
        if (handle) {
            rcEnc->rcCreateColorBufferWithHandle(rcEnc, width, height, format, handle);
        }
        if (!handle || rcEnc->rcOpenColorBuffer2(rcEnc, handle) != 0) {
            mesa_loge("the host made no buffer of %ux%u", width, height);
            close(name);
            return nullptr;
        }
        return std::make_shared<HostedResource>(name, handle, size);
    }

    // The descriptor is the driver's from here on, as Vulkan says of one that was imported.
    VirtGpuResourcePtr importBlob(const struct VirtGpuExternalHandle& imported) override {
        const int name = static_cast<int>(imported.osHandle);
        const uint32_t handle = handleOf(name);
        ExtendedRCEncoderContext* rcEnc = renderControl();
        if (!handle || !rcEnc || rcEnc->rcOpenColorBuffer2(rcEnc, handle) != 0) {
            // It is memory of the guest's own, or another program's that is gone.
            return nullptr;
        }
        return std::make_shared<HostedResource>(name, handle, 0);
    }
};

}  // namespace

VirtGpuDevice* hostedCreateVirtGpuDevice(enum VirtGpuCapset capset) {
    return new HostedDevice(capset);
}

// The kernel has it while the host has a renderer.
bool hostedRenderNode(int64_t* majorOut, int64_t* minorOut) {
    struct stat about = {};
    if (stat("/dev/dri/renderD128", &about) != 0 || !S_ISCHR(about.st_mode)) {
        *majorOut = *minorOut = 0;
        return false;
    }
    *majorOut = major(about.st_rdev);
    *minorOut = minor(about.st_rdev);
    return true;
}
