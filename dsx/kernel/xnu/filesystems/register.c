/* SPDX-License-Identifier: Apache-2.0 */
/*
 * Gives the kernel HFS Plus, which is linked into it. On a Mac it is an extension, whose start does
 * this (hfs_iokit.cpp), and which asks IOKit about the disks. This kernel has none that IOKit knows.
 */
#include <mach/mach_types.h>
#include <sys/param.h>
#include <sys/mount.h>
#include <sys/systm.h>
#include <sys/sysctl.h>
#include <libkern/libkern.h>
#include <libkern/OSKextLib.h>

#include "hfs.h"
#include "hfs_cnode.h"
#include "hfs_dbg.h"
#include "hfs_iokit.h"
#include "../hfs_encodings/hfs_encodings_internal.h"

extern void dsx_filesystems_register(void);

extern struct vnodeopv_desc hfs_vnodeop_opv_desc;
extern struct vnodeopv_desc hfs_specop_opv_desc;
extern struct vnodeopv_desc hfs_fifoop_opv_desc;
extern struct vfsops hfs_vfsops;

/* Whether a broken rule of HFS's own ends the kernel, which an extension of a release leaves off. */
bool panic_on_assert;

void
dsx_filesystems_register(void)
{
	static vfstable_t handle;
	struct vnodeopv_desc *operations[] = {
		&hfs_vnodeop_opv_desc,
		&hfs_specop_opv_desc,
		&hfs_fifoop_opv_desc,
	};
	struct vfs_fsentry entry = {
		.vfe_vfsops = &hfs_vfsops,
		.vfe_vopcnt = sizeof(operations) / sizeof(operations[0]),
		.vfe_opvdescs = operations,
		.vfe_fsname = "hfs",
		.vfe_flags = VFS_TBLNOTYPENUM | VFS_TBLLOCALVOL | VFS_TBLREADDIR_EXTENDED |
	    VFS_TBL64BITREADY | VFS_TBLVNOP_PAGEOUTV2 | VFS_TBLVNOP_PAGEINV2 |
	    VFS_TBLTHREADSAFE | VFS_TBLCANMOUNTROOT | VFS_TBLNATIVEXATTR,
	};
	uint32_t processors;
	size_t size = sizeof(processors);
	errno_t error;

	hfs_converterinit();
	error = vfs_fsadd(&entry, &handle);
	if (error != 0) {
		printf("dsx: the kernel has no HFS Plus: error %d\n", error);
		return;
	}
	hfs_init_zones();
	hfs_sysctl_register();

	if (sysctlbyname("hw.physicalcpu", &processors, &size, NULL, 0) == 0) {
		if (2 * processors > MAX_CACHED_ORIGINS_DEFAULT) {
			_hfs_max_origins = 2 * processors;
			_hfs_max_file_origins = 2 * processors;
		} else if (2 * processors > MAX_CACHED_FILE_ORIGINS_DEFAULT) {
			_hfs_max_file_origins = 2 * processors;
		}
	}
}

/* An extension in use is kept from being unloaded. This is no extension, and has no number of one. */
OSKextLoadTag
OSKextGetCurrentLoadTag(void)
{
	return kOSKextInvalidLoadTag;
}

/* No disk of this kernel's can be taken out. */
int
hfs_is_ejectable(__unused const char *cdev_name)
{
	return 0;
}

/* Each volume has its journal inside itself. */
void
hfs_iterate_media_with_content(__unused const char *content_uuid_cstring,
    __unused int (*func)(const char *bsd_name, const char *uuid_str, void *arg), __unused void *arg)
{
}

/* A journal is marked with the machine it was written on. This one has no number, and says none. */
kern_return_t
hfs_get_platform_serial_number(__unused char *serial_number_str, __unused uint32_t len)
{
	return KERN_NOT_SUPPORTED;
}
