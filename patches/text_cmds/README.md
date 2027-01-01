# text_cmds

Applies to text_cmds 199, commit `592aaf8a50aa5810ee8183df20f0ba48bb23aa7e` of
<https://github.com/apple-oss-distributions/text_cmds>. The patch is under the licence of the file it
changes (BSD-2-Clause).

## 0001-build-grep-without-the-libraries-of-compression.patch

macOS's `grep` searches compressed files itself, with zlib, bzip2 and liblzma. DSG has none of them
yet. With `WITHOUT_COMPRESSION` `grep` is built without, and `-Z`, `-J` and `-X` search a file as it is.
The setting goes when DSG has the three libraries.

Text for upstream:

> **Let grep be built without zlib, bzip2 and liblzma**
>
> grep/file.c includes the three libraries whenever it is built for macOS. `WITHOUT_COMPRESSION` leaves
> them out, for a system that does not have them. Nothing changes without it.
