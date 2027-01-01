# ncurses

Applies to Apple's ncurses 79, commit `1d2f7b26157890a542d967be0d1236e7a97f8f5b` of
<https://github.com/apple-oss-distributions/ncurses>. The patch is under ncurses' own licence (MIT).

## 0001-give-mkfallback.sh-the-program-it-takes-its-third-argument-for.patch

Text for upstream:

> **Pass tic to MKfallback.sh**
>
> `MKfallback.sh` takes the folder of the descriptions, their source and the path of `tic`, and shifts
> three times. `derived_sources.sh` passes the first two. With a shell whose `shift` fails when there is
> nothing left, such as dash, the script ends there and fallback.c is empty. Nothing else changes: `tic`
> is run only when terminals are named, and none is.
