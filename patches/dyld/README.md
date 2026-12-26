# dyld

Applies to dyld 1378, commit `fd8d0c4d52320ebf64db34f3cb280310d905c5ae` of
<https://github.com/apple-oss-distributions/dyld>. The patch is under the Apple Public Source
License 2.0.

## 0001-return-no-error-where-nothing-was-checked.patch

Text for upstream:

> **Return no error from LinkerOptimizationHints::valid()**
>
> `LinkerOptimizationHints::valid()` returns `std::move(lohErr)`, and nothing in the published file
> declares `lohErr`: the loop that sets it is not in the published source. The library `libmach_o`
> therefore does not compile. This returns `Error::none()`, which is what the function returns when
> no hint is checked.
