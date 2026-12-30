// SPDX-License-Identifier: GPL-2.0-only OR Apache-2.0
/*
 * What the guest's own programs say of a process that nobody else says anything of: a Linux
 * distribution has no manager of apps that rates them, but the program that shows their windows knows
 * when the user sees none of an app's, and the one that plays their sound whose is heard.
 *
 * Both write to the device dsx-state, one line in each write:
 *
 *   away <process>    the user sees no window of the process: each is minimized, or behind others
 *   shown <process>   not so any more
 *   heard <process>   one more sound of the process plays
 *   quiet <process>   one less
 *
 * A process is told of as away while that is so and nothing of it is heard. That is of this
 * process alone: what it starts, as a terminal's shell and what that builds, begins as any other, and so
 * does another program that it goes on with. The number is the writer's own for the process.
 *
 * The device is root's, and who opened it as root may go on as another user, who then speaks of that
 * user's processes only.
 */

#include <linux/cred.h>
#include <linux/errno.h>
#include <linux/fs.h>
#include <linux/init.h>
#include <linux/kernel.h>
#include <linux/miscdevice.h>
#include <linux/mm_types.h>
#include <linux/module.h>
#include <linux/mutex.h>
#include <linux/oom.h>
#include <linux/pid.h>
#include <linux/rcupdate.h>
#include <linux/sched.h>
#include <linux/sched/mm.h>
#include <linux/sched/signal.h>
#include <linux/sched/task.h>
#include <linux/string.h>
#include <linux/uaccess.h>
#include <linux/uidgid.h>

#include <asm/state.h>

/* Two that speak of one process at once are told of one after the other. */
static DEFINE_MUTEX(saying);

static bool may_say(struct task_struct *task)
{
	kuid_t own = current_euid();

	return uid_eq(own, GLOBAL_ROOT_UID) || uid_eq(own, task_uid(task));
}

/* Changes what is known of `mm`. Whether `word` is one that is known. */
static bool take(struct mm_struct *mm, const char *word)
{
	if (!strcmp(word, "away"))
		WRITE_ONCE(mm->context.away, true);
	else if (!strcmp(word, "shown"))
		WRITE_ONCE(mm->context.away, false);
	else if (!strcmp(word, "heard"))
		atomic_inc(&mm->context.heard);
	else if (!strcmp(word, "quiet"))
		atomic_dec_if_positive(&mm->context.heard);
	else
		return false;
	return true;
}

int hosted_state_say(char *text)
{
	struct task_struct *task, *thread;
	const char *word = strsep(&text, " ");
	pid_t number;
	int err;

	if (!text)
		return -EINVAL;
	err = kstrtoint(text, 10, &number);
	if (err)
		return err;
	rcu_read_lock();
	task = find_task_by_vpid(number);
	if (task)
		get_task_struct(task);
	rcu_read_unlock();
	if (!task)
		return -ESRCH;
	err = -EPERM;
	if (!may_say(task))
		goto out;
	mutex_lock(&saying);
	err = -ESRCH;
	/* One that has ended meanwhile has no memory to tell of. */
	thread = find_lock_task_mm(task);
	if (thread) {
		err = -EINVAL;
		if (take(thread->mm, word)) {
			hosted_state_tell(thread, thread->mm);
			err = 0;
		}
		task_unlock(thread);
	}
	mutex_unlock(&saying);
out:
	put_task_struct(task);
	return err;
}

static ssize_t state_write(struct file *file, const char __user *from, size_t count,
			   loff_t *position)
{
	char text[32];
	int err;

	if (!count || count >= sizeof(text))
		return -EINVAL;
	if (copy_from_user(text, from, count))
		return -EFAULT;
	text[count - (text[count - 1] == '\n')] = 0;
	err = hosted_state_say(text);
	return err ? err : count;
}

static const struct file_operations state_operations = {
	.owner = THIS_MODULE,
	.write = state_write,
	.llseek = noop_llseek,
};

static struct miscdevice state_device = {
	.minor = MISC_DYNAMIC_MINOR,
	.name = "dsx-state",
	.mode = 0600,
	.fops = &state_operations,
};
builtin_misc_device(state_device);
