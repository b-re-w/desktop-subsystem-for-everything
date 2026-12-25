# objc4

Applies to objc4 951.7, commit `ebfe77e64331034c867285a95d3ac205203291d5` of
<https://github.com/apple-oss-distributions/objc4>. The patch is under the Apple Public Source
License 2.0.

## 0001-look-up-swift-s-functions-without-the-linker-s-delay-l.patch

The runtime calls `swift_retain` and `swift_release` directly for Swift's objects. It must not load
libswiftCore into a program that has none, so Apple's build links with `-delay-lswiftCore`: the
linker writes a small function that loads the library and looks the name up at the first use. LLVM's
linker has no such option, and a name that is simply left open would keep dyld from loading libobjc.
With `OBJC_WITHOUT_DELAY_INIT` set, the runtime does the lookup itself, once and at the same moment.
Every later call goes through the same pointer as before. The patch goes when the linker has the
option.

Text for upstream:

> **Allow a build with a linker that has no `-delay-l`**
>
> `NSObject.mm` relies on the linker's `-delay-lswiftCore` for `swift_retain` and `swift_release`.
> Linkers without that option, such as LLVM's, cannot link libobjc. With `OBJC_WITHOUT_DELAY_INIT`
> set, `_initializeSwiftRefcounting()` finds the two functions with `dlopen(3)` and `dlsym(3)`.
> Nothing changes without the setting.
