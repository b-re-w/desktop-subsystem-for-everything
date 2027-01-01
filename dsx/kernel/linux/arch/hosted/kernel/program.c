// SPDX-License-Identifier: GPL-2.0-only OR Apache-2.0
/*
 * Which program of the host's a process runs from. The host has one program for every process of
 * the guest, and may have others for those a user knows by a name of their own. Whoever makes such a
 * process says the name before, in /sys/kernel/security/dsx_program/child, and the host is told it
 * as it is asked for the process (space_program()). What a name means is the host's alone.
 *
 * Each write is one of these, and is about the next process that the writer makes by fork:
 *
 *   name <text>   the process goes by <text>, and so do those it makes, whatever they run
 *   names         the process may write this file too, about its own children
 *   none          neither
 *
 * A write takes the place of the one before, and the fork uses it up. A process that nobody said
 * anything of goes by its maker's name.
 *
 *   own <text>    the next program that the writer itself runs goes by <text>, and so does what it makes
 *
 * is for a process that somebody else made: a service manager knows no names.
 *
 * A name can show a process as something it is not, so root alone writes the file, and those it let
 * do so with `names`, whose children may not. Whoever root gives the file open writes it as root would,
 * as with any file. SELinux keeps the file's label to the programs that are to.
 */

#include <linux/cred.h>
#include <linux/err.h>
#include <linux/fs.h>
#include <linux/init.h>
#include <linux/kernel.h>
#include <linux/mm_types.h>
#include <linux/mutex.h>
#include <linux/refcount.h>
#include <linux/sched.h>
#include <linux/security.h>
#include <linux/slab.h>
#include <linux/string.h>
#include <linux/uaccess.h>
#include <linux/uidgid.h>
#include <linux/wait.h>

#include <asm/host.h>
#include <asm/program.h>

#include "program.h"

/* Held to change what a process says of its children: its threads share it. */
static DEFINE_MUTEX(saying);

struct hosted_program_name *hosted_program_name_get(struct hosted_program_name *name)
{
	if (name)
		refcount_inc(&name->users);
	return name;
}

void hosted_program_name_put(struct hosted_program_name *name)
{
	if (name && refcount_dec_and_test(&name->users))
		kfree(name);
}

struct hosted_program_name *hosted_program_name_new(const char *text)
{
	struct hosted_program_name *name;
	size_t at;

	for (at = 0; text[at]; at++)
		if ((unsigned char)text[at] < ' ' || text[at] == 0x7f)
			return ERR_PTR(-EINVAL);
	if (!at || at > HOSTED_NAME_LONGEST)
		return ERR_PTR(-EINVAL);
	name = kmalloc(struct_size(name, text, at), GFP_KERNEL);
	if (!name)
		return ERR_PTR(-ENOMEM);
	refcount_set(&name->users, 1);
	name->length = at;
	memcpy(name->text, text, at);
	return name;
}

void hosted_program_begin(struct task_struct *task, struct mm_struct *mm)
{
	struct mm_struct *maker = current->mm;

	/* It is a copy of its maker's until here, or zero. */
	mm->context.name = NULL;
	mm->context.child_name = NULL;
	mm->context.names = false;
	mm->context.child_names = false;
	mm->context.child_said = false;
	mm->context.own_name = NULL;
	/* What it said of its next program counts more than which file that is. */
	if (task == current && maker && maker != mm) {
		mutex_lock(&saying);
		mm->context.name = maker->context.own_name;
		maker->context.own_name = NULL;
		mutex_unlock(&saying);
		if (mm->context.name) {
			hosted_program_task_end(task);
			return;
		}
	}
	/* The file that the process runs next has a name of its own (kernel/program_files.c). */
	if (task == current && current->thread.runs) {
		mm->context.name = current->thread.runs;
		current->thread.runs = NULL;
		return;
	}
	if (!maker || maker == mm)
		return;
	/* A new program of the process itself. */
	if (task == current) {
		mm->context.name = hosted_program_name_get(maker->context.name);
		return;
	}
	mutex_lock(&saying);
	if (maker->context.child_said) {
		mm->context.name = maker->context.child_name;
		mm->context.names = maker->context.child_names;
		maker->context.child_name = NULL;
		maker->context.child_names = false;
		maker->context.child_said = false;
	} else {
		mm->context.name = hosted_program_name_get(maker->context.name);
	}
	mutex_unlock(&saying);
}

void hosted_program_task_end(struct task_struct *task)
{
	hosted_program_name_put(task->thread.runs);
	task->thread.runs = NULL;
}

void hosted_program_end(struct mm_struct *mm)
{
	hosted_program_name_put(mm->context.name);
	hosted_program_name_put(mm->context.child_name);
	hosted_program_name_put(mm->context.own_name);
	mm->context.name = NULL;
	mm->context.child_name = NULL;
	mm->context.own_name = NULL;
}

bool hosted_program_same(const struct mm_struct *mm, const struct mm_struct *other)
{
	const struct hosted_program_name *one = mm->context.name, *two = other->context.name;

	if (one == two)
		return true;
	return one && two && one->length == two->length && !memcmp(one->text, two->text, one->length);
}

const char *hosted_program_name(const struct mm_struct *mm, unsigned long *length)
{
	const struct hosted_program_name *name = mm->context.name;

	*length = name ? name->length : 0;
	return name ? name->text : "";
}

/* Those whose host process waits for the host to know which program it is of. */
static DECLARE_WAIT_QUEUE_HEAD(asked);

void hosted_program_interrupt(void)
{
	wake_up_all(&asked);
}

void hosted_program_tell(struct mm_struct *mm)
{
	const struct hosted_program_name *name = mm->context.name;

	/* One that is killed meanwhile needs no program of its own any more. */
	if (name)
		wait_event_killable(asked, !hosted_host->space_program(mm->context.space,
								       name->text, name->length));
}

/* The next program of the running process. A thread of it that says the same at once loses. */
static int say_own(struct mm_struct *mm, const char *text)
{
	struct hosted_program_name *name = hosted_program_name_new(text), *before;

	if (IS_ERR(name))
		return PTR_ERR(name);
	mutex_lock(&saying);
	before = mm->context.own_name;
	mm->context.own_name = name;
	mutex_unlock(&saying);
	hosted_program_name_put(before);
	return 0;
}

int hosted_program_say(const char *text, bool by_root)
{
	struct mm_struct *mm = current->mm;
	struct hosted_program_name *name = NULL, *before;
	bool names = false;

	if (!mm)
		return -EINVAL;
	by_root |= uid_eq(current_fsuid(), GLOBAL_ROOT_UID);
	if (!by_root && !mm->context.names)
		return -EPERM;
	/* Leave to name children is none to be another program oneself. */
	if (str_has_prefix(text, "own "))
		return by_root ? say_own(mm, text + strlen("own ")) : -EPERM;

	if (str_has_prefix(text, "name ")) {
		name = hosted_program_name_new(text + strlen("name "));
		if (IS_ERR(name))
			return PTR_ERR(name);
	} else if (!strcmp(text, "names")) {
		names = true;
	} else if (strcmp(text, "none")) {
		return -EINVAL;
	}

	mutex_lock(&saying);
	before = mm->context.child_name;
	mm->context.child_name = name;
	mm->context.child_names = names;
	mm->context.child_said = true;
	mutex_unlock(&saying);
	hosted_program_name_put(before);
	return 0;
}

static ssize_t child_write(struct file *file, const char __user *from, size_t count,
			   loff_t *position)
{
	char text[HOSTED_NAME_LONGEST + 8];
	int err;

	if (!count || count >= sizeof(text))
		return -EINVAL;
	if (copy_from_user(text, from, count))
		return -EFAULT;
	text[count - (text[count - 1] == '\n')] = 0;
	err = hosted_program_say(text, uid_eq(file->f_cred->fsuid, GLOBAL_ROOT_UID));
	return err ? err : count;
}

static const struct file_operations child_operations = {
	.write = child_write,
	.llseek = noop_llseek,
};

static int __init program_file(void)
{
	struct dentry *folder, *child;

	folder = securityfs_create_dir("dsx_program", NULL);
	if (IS_ERR(folder))
		return PTR_ERR(folder);
	/* Whom root let write it runs as another user. What it may do is asked at each write. */
	child = securityfs_create_file("child", 0222, folder, NULL, &child_operations);
#ifdef CONFIG_HOSTED_PROGRAM_FILES
	if (!IS_ERR(child))
		child = securityfs_create_file("files", 0200, folder, NULL,
					       &hosted_named_files_operations);
#endif
	return PTR_ERR_OR_ZERO(child);
}
fs_initcall(program_file);
