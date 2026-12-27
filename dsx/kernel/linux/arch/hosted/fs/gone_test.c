// SPDX-License-Identifier: GPL-2.0-only OR Apache-2.0
/*
 * nfr5_a_walk_of_a_path_that_meets_a_folder_as_it_goes_is_done_again
 *
 * A walk of a path holds nothing at first, so a folder of /data's may go while the walk asks whether it may pass
 * there, as names that nobody uses go when memory is short. The folder has no inode of ext4's any more then. The
 * kernel ended as it asked that.
 */

#include <linux/errno.h>
#include <linux/fs.h>
#include <linux/init.h>
#include <linux/mnt_idmapping.h>
#include <linux/printk.h>
#include <linux/rcupdate.h>
#include <linux/slab.h>

#include "data_inode.h"

static int __init gone_test(void)
{
	struct data_inode *gone = kzalloc(sizeof(*gone), GFP_KERNEL);
	int said = 0;

	if (gone) {
		rcu_read_lock();
		said = data_permission(&nop_mnt_idmap, &gone->vfs, MAY_EXEC | MAY_NOT_BLOCK);
		rcu_read_unlock();
	}
	kfree(gone);
	pr_info("hosted_gone: %s: a walk that met a folder as it went was told %d\n",
		said == -ECHILD ? "PASSED" : "FAILED", said);
	return 0;
}
late_initcall(gone_test);
