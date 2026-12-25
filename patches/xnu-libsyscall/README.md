# XNU's libsyscall

Applies to XNU 12377.121.6, commit `ac9718fb1af618d5ce8678d0dc6e8a58f252216f` of
<https://github.com/apple-oss-distributions/xnu>, and changes only `libsyscall/`, which is the source
of `libsystem_kernel`. The patch is under the Apple Public Source License 2.0. The changes to the
kernel itself are in `dsx/kernel/xnu/patches/`.

## 0001-describe-iokit-s-errors-without-the-usb-and-firewire-headers.patch

Text for upstream:

> **Build mach_error's IOKit table without the USB and FireWire headers**
>
> `err_iokit.sub` includes `IOKit/usb/USB.h` and `IOKit/firewire/IOFireWireLib.h` on macOS. The
> projects these come from are not among the published sources of this release, so libsyscall cannot
> be built from published sources. With this change the texts for USB and FireWire errors are left out
> when the headers are not there. `mach_error_string()` then answers such an error with
> "unknown error code". Nothing changes when the headers exist.
