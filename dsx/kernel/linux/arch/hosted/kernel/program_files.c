// SPDX-License-Identifier: GPL-2.0-only OR Apache-2.0
/*
 * The names that programs go by for the host by the file they are run from (kernel/program.c says what a
 * name is). For a guest whose apps nobody starts who could name them: a Linux distribution's are started
 * by its session manager, by a shell or by another app, and a program's file is the same whoever runs it.
 *
 * Root says which files are an app's, in /sys/kernel/security/dsx_program/files, over one open of it:
 *
 *   <descriptor> <name>   whoever runs the file that the writer has open as <descriptor> goes by <name>
 *   end                   that is all: this list takes the place of the one before
 *
 * Without the end nothing changes, so a writer that dies leaves the list there was. A process that runs a
 * file of the list goes by its name from then on, and so does what it makes and runs; one that runs
 * another file goes on by the name it has. Of a script it is the script's own file that counts, and not
 * its interpreter's.
 *
 * A file is known by its number on its device, as the same path is another file in a container. One that a
 * package replaces has another number: whoever keeps the list says it again then.
 */

#include <linux/cred.h>
#include <linux/err.h>
#include <linux/file.h>
#include <linux/fs.h>
#include <linux/init.h>
#include <linux/kdev_t.h>
#include <linux/kernel.h>
#include <linux/mm.h>
#include <linux/mutex.h>
#include <linux/rcupdate.h>
#include <linux/sched.h>
#include <linux/security.h>
#include <linux/slab.h>
#include <linux/sort.h>
#include <linux/string.h>
#include <linux/uaccess.h>
#include <linux/uidgid.h>

#include <asm/program.h>

#include "program.h"

struct named_file {
	dev_t device;
	unsigned long number;
	struct hosted_program_name *name;
};

struct hosted_named_files {
	/* Held to add to a list that is being said. */
	struct mutex lock;
	unsigned int count, room;
	/* In the order of their numbers once the list is said. */
	struct named_file *files;
};

/* NULL while no file has a name. */
static struct hosted_named_files __rcu *now;
/* Held by who changes it. */
static DEFINE_MUTEX(changing);

struct hosted_named_files *hosted_named_files_new(void)
{
	struct hosted_named_files *said = kzalloc(sizeof(*said), GFP_KERNEL);

	if (said)
		mutex_init(&said->lock);
	return said;
}

/* Nobody reads the list any more. */
void hosted_named_files_free(struct hosted_named_files *said)
{
	unsigned int at;

	if (!said)
		return;
	for (at = 0; at < said->count; at++)
		hosted_program_name_put(said->files[at].name);
	kvfree(said->files);
	kfree(said);
}

static int make_room(struct hosted_named_files *said)
{
	unsigned int room = said->room ? 2 * said->room : 64;
	struct named_file *files;

	if (said->count < said->room)
		return 0;
	if (said->count >= HOSTED_NAMED_FILES_MOST)
		return -ENOSPC;
	files = kvmalloc_array(room, sizeof(*files), GFP_KERNEL);
	if (!files)
		return -ENOMEM;
	if (said->count)
		memcpy(files, said->files, said->count * sizeof(*files));
	kvfree(said->files);
	said->files = files;
	said->room = room;
	return 0;
}

int hosted_named_files_add(struct hosted_named_files *said, const struct inode *inode,
			   const char *text)
{
	struct hosted_program_name *name;
	int err;

	if (!S_ISREG(inode->i_mode))
		return -EINVAL;
	name = hosted_program_name_new(text);
	if (IS_ERR(name))
		return PTR_ERR(name);
	mutex_lock(&said->lock);
	err = make_room(said);
	if (!err)
		said->files[said->count++] = (struct named_file){
			.device = inode->i_sb->s_dev,
			.number = inode->i_ino,
			.name = name,
		};
	mutex_unlock(&said->lock);
	if (err)
		hosted_program_name_put(name);
	return err;
}

static int by_number(const void *one, const void *other)
{
	const struct named_file *a = one, *b = other;

	if (a->device != b->device)
		return a->device < b->device ? -1 : 1;
	if (a->number != b->number)
		return a->number < b->number ? -1 : 1;
	return 0;
}

int hosted_named_files_end(struct hosted_named_files *said)
{
	struct hosted_named_files *next = hosted_named_files_new(), *before;
	unsigned int at;

	if (!next)
		return -ENOMEM;
	mutex_lock(&said->lock);
	sort(said->files, said->count, sizeof(*said->files), by_number, NULL);
	for (at = 1; at < said->count; at++) {
		if (by_number(&said->files[at - 1], &said->files[at]))
			continue;
		/* Whose it would be is not known. */
		mutex_unlock(&said->lock);
		kfree(next);
		return -EEXIST;
	}
	/* What is said over the same open after this is of a list of its own. */
	swap(next->count, said->count);
	swap(next->room, said->room);
	swap(next->files, said->files);
	mutex_unlock(&said->lock);

	mutex_lock(&changing);
	before = rcu_dereference_protected(now, lockdep_is_held(&changing));
	rcu_assign_pointer(now, next);
	mutex_unlock(&changing);
	if (before) {
		synchronize_rcu();
		hosted_named_files_free(before);
	}
	return 0;
}

/* The name of the file, held, or NULL. */
static struct hosted_program_name *name_of(const struct inode *inode)
{
	const struct named_file wanted = {
		.device = inode->i_sb->s_dev,
		.number = inode->i_ino,
	};
	struct hosted_program_name *name = NULL;
	const struct hosted_named_files *list;
	unsigned int from = 0, to, at;
	int order;

	rcu_read_lock();
	list = rcu_dereference(now);
	to = list ? list->count : 0;
	while (from < to) {
		at = from + (to - from) / 2;
		order = by_number(&wanted, &list->files[at]);
		if (!order) {
			name = hosted_program_name_get(list->files[at].name);
			break;
		}
		if (order < 0)
			to = at;
		else
			from = at + 1;
	}
	rcu_read_unlock();
	return name;
}

/*
 * A program opens the file it is to run, and makes the address space of that one right after. The name is
 * kept with the task in between: threads that share their memory may each be at one.
 */
static void opened(const struct inode *inode)
{
	hosted_program_name_put(current->thread.runs);
	current->thread.runs = name_of(inode);
}

/*
 * The linker sends every caller here (--wrap in the Makefile). A module of the kernel's security would hear
 * of it as well, but it would take a place among the few that a kernel is made with, and one that finds
 * none there ends the kernel as it starts. What an interpreter or a loader is opened for comes later in the
 * same call, when the task is told to be at it.
 */
int __real_security_file_open(struct file *file);
int __wrap_security_file_open(struct file *file);

int __wrap_security_file_open(struct file *file)
{
	int err = __real_security_file_open(file);

	if (!err && unlikely(file->f_flags & __FMODE_EXEC) && !current->in_execve)
		opened(file_inode(file));
	return err;
}

static int files_open(struct inode *inode, struct file *file)
{
	if (!uid_eq(current_fsuid(), GLOBAL_ROOT_UID))
		return -EPERM;
	file->private_data = hosted_named_files_new();
	return file->private_data ? nonseekable_open(inode, file) : -ENOMEM;
}

static ssize_t files_write(struct file *file, const char __user *from, size_t count,
			   loff_t *position)
{
	struct hosted_named_files *said = file->private_data;
	/* A descriptor, a space, a name and the line's end. */
	char text[HOSTED_NAME_LONGEST + 16];
	struct file *named;
	unsigned int number;
	char *name = text;
	int err;

	if (!count || count >= sizeof(text))
		return -EINVAL;
	if (copy_from_user(text, from, count))
		return -EFAULT;
	text[count - (text[count - 1] == '\n')] = 0;
	if (!strcmp(text, "end")) {
		err = hosted_named_files_end(said);
		return err ? err : count;
	}
	strsep(&name, " ");
	if (!name || kstrtouint(text, 10, &number))
		return -EINVAL;
	/* One that was opened only to name it is as good. */
	named = fget_raw(number);
	if (!named)
		return -EBADF;
	err = hosted_named_files_add(said, file_inode(named), name);
	fput(named);
	return err ? err : count;
}

static int files_release(struct inode *inode, struct file *file)
{
	hosted_named_files_free(file->private_data);
	return 0;
}

const struct file_operations hosted_named_files_operations = {
	.open = files_open,
	.write = files_write,
	.release = files_release,
};
