# objc4

Applies to objc4 951.7, commit `ebfe77e64331034c867285a95d3ac205203291d5` of
<https://github.com/apple-oss-distributions/objc4>. The patches are under the Apple Public
Source License 2.0.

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

## 0002-find-the-static-initializers-by-the-header.patch

At its start the runtime looks for static initializers in itself, which a release build must not
have. It finds them with the linker's `section$start$__TEXT$__init_offsets` and `section$end$...`.
A library without static initializers has no such section. For these names LLVM's linker takes its
own `__init_offsets` section, leaves it out when it is empty, and then never gives the names their
address: they keep the value -1 they were made with, and the link ends with `rebase target address
0xffffffffffffffff does not fit into chained fixup` (`createBoundarySymbol()` in
`lld/MachO/SymbolTable.cpp` and `assignAddresses()` in `lld/MachO/Writer.cpp` of LLVM 20.1.8). The
patch asks `getsectiondata(3)`, which says that the section is not there. A debug build still finds
its initializers.

Text for upstream:

> **Find libobjc's static initializers with `getsectiondata`**
>
> `getLibobjcInitializerOffsets()` uses the linker's `section$start$` and `section$end$` names for
> `__TEXT,__init_offsets`. A release build has no static initializers and so no such section, and
> LLVM's linker cannot give an address to the bounds of its own section when that is empty. Reading
> the section from the header works with every linker and gives a count of zero when it is missing.
