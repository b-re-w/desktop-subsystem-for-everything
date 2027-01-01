// SPDX-License-Identifier: GPL-2.0-only OR Apache-2.0
/*
 * x_fr2_a_program_goes_by_the_name_of_the_file_it_is_run_from
 *
 * An app has its name whoever runs it, and what it makes and runs has it too. The shell that ran it goes by
 * no name after that, as it did before, and a script goes by its own name and not by its interpreter's.
 *
 * x_fr2_only_a_whole_list_of_files_counts
 *
 * A list that was not said to its end changes nothing, nor does one that gives a file two names.
 */

#include <linux/completion.h>
#include <linux/err.h>
#include <linux/file.h>
#include <linux/fs.h>
#include <linux/init.h>
#include <linux/kthread.h>
#include <linux/mm.h>
#include <linux/sched.h>
#include <linux/sched/mm.h>
#include <linux/string.h>

#include <asm/program.h>

#include "program.h"

#define CALCULATOR	"/hosted_test_calculator"
#define BROWSER		"/hosted_test_browser"
/* No app's. */
#define TOOL		"/hosted_test_tool"

static bool __init goes_by(const struct mm_struct *mm, const char *text)
{
	unsigned long length;
	const char *name = hosted_program_name(mm, &length);

	return length == strlen(text) && !memcmp(name, text, length);
}

static const char *__init make_file(const char *path)
{
	struct file *file = filp_open(path, O_CREAT | O_WRONLY, 0755);

	if (IS_ERR(file))
		return "a file could not be made";
	fput(file);
	return NULL;
}

static int __init name_file(struct hosted_named_files *said, const char *path, const char *name)
{
	struct file *file = filp_open(path, O_RDONLY, 0);
	int err;

	if (IS_ERR(file))
		return PTR_ERR(file);
	err = hosted_named_files_add(said, file_inode(file), name);
	fput(file);
	return err;
}

/* `mm` becomes that of a process which the one of `maker` makes by fork. */
static void __init forks(struct mm_struct *maker, struct mm_struct *mm)
{
	kthread_use_mm(maker);
	hosted_program_end(mm);
	hosted_program_begin(&init_task, mm);
	kthread_unuse_mm(maker);
}

static bool __init opens(const char *path)
{
	struct file *file = open_exec(path);

	if (IS_ERR(file))
		return false;
	exe_file_allow_write_access(file);
	fput(file);
	return true;
}

/* `mm` becomes that of the program at `path`, which the process of `before` goes on with. */
static bool __init runs(struct mm_struct *before, struct mm_struct *mm, const char *path)
{
	bool opened;

	kthread_use_mm(before);
	hosted_program_end(mm);
	opened = opens(path);
	hosted_program_begin(current, mm);
	kthread_unuse_mm(before);
	return opened;
}

static const char *__init x_fr2_only_a_whole_list_of_files_counts(struct mm_struct *shell,
								  struct mm_struct *app)
{
	struct hosted_named_files *said = hosted_named_files_new();
	const char *wrong = NULL;

	if (!said)
		return "no memory";
	if (name_file(said, CALCULATOR, "calculator") || name_file(said, "/", "folder") != -EINVAL ||
	    name_file(said, TOOL, "") != -EINVAL)
		wrong = "a file could not be named, or what is none could";
	if (!wrong && (!runs(shell, app, CALCULATOR) || !goes_by(app, "")))
		wrong = "a list without its end counted";
	if (!wrong && (name_file(said, CALCULATOR, "other") || hosted_named_files_end(said) != -EEXIST))
		wrong = "a file was given two names";
	if (!wrong && (!runs(shell, app, CALCULATOR) || !goes_by(app, "")))
		wrong = "a list that was refused counted";
	hosted_named_files_free(said);
	return wrong;
}

static const char *__init
x_fr2_a_program_goes_by_the_name_of_the_file_it_is_run_from(struct mm_struct *shell,
							    struct mm_struct *child,
							    struct mm_struct *app,
							    struct mm_struct *next)
{
	struct hosted_named_files *said = hosted_named_files_new();
	const char *wrong = NULL;

	if (!said)
		return "no memory";
	if (name_file(said, CALCULATOR, "calculator") || name_file(said, BROWSER, "browser") ||
	    hosted_named_files_end(said))
		wrong = "the list was refused";

	forks(shell, child);
	if (!wrong && !goes_by(child, ""))
		wrong = "a shell's child goes by a name before it runs an app";
	if (!wrong && (!runs(child, app, CALCULATOR) || !goes_by(app, "calculator")))
		wrong = "an app does not go by its name";
	if (!wrong && hosted_program_same(child, app))
		wrong = "a process that got a name counts as the one it was";
	/* The app ended, and the shell runs what is no app's. */
	forks(shell, child);
	if (!wrong && (!goes_by(shell, "") || !goes_by(child, "") || !runs(child, next, TOOL) ||
		       !goes_by(next, "")))
		wrong = "a shell has the name of an app it ran";

	/* What an app makes is its own, until that is another app. */
	forks(app, child);
	if (!wrong && (!goes_by(child, "calculator") || !runs(child, next, TOOL) ||
		       !goes_by(next, "calculator") || !hosted_program_same(child, next)))
		wrong = "what an app runs does not go by the app's name";
	if (!wrong && (!runs(child, next, BROWSER) || !goes_by(next, "browser") ||
		       !goes_by(app, "calculator")))
		wrong = "an app that another one runs does not go by its own name";
	/* It says more than who forks. */
	kthread_use_mm(shell);
	if (!wrong && hosted_program_say("name given", false))
		wrong = "root could not name a process";
	kthread_unuse_mm(shell);
	forks(shell, child);
	if (!wrong && (!goes_by(child, "given") || !runs(child, next, BROWSER) ||
		       !goes_by(next, "browser")))
		wrong = "an app goes by the name its maker was given";

	/* The interpreter of a script is opened once the task is at the new program. */
	kthread_use_mm(shell);
	hosted_program_end(next);
	opens(CALCULATOR);
	hosted_program_begin(current, next);
	current->in_execve = 1;
	opens(BROWSER);
	current->in_execve = 0;
	kthread_unuse_mm(shell);
	if (!wrong && (!goes_by(next, "calculator") || !runs(shell, next, TOOL) || !goes_by(next, "")))
		wrong = "a script goes by the name of its interpreter";

	/* The next list takes the place of this one. */
	if (!wrong && (name_file(said, BROWSER, "browser") || hosted_named_files_end(said) ||
		       !runs(shell, next, CALCULATOR) || !goes_by(next, "") ||
		       !runs(shell, next, BROWSER) || !goes_by(next, "browser")))
		wrong = "a list did not take the place of the one before";
	if (!wrong && (hosted_named_files_end(said) || !runs(shell, next, BROWSER) || !goes_by(next, "")))
		wrong = "an empty list left a name";
	hosted_named_files_free(said);
	return wrong;
}

static DECLARE_COMPLETION(done);

static int __init files_run(void *unused)
{
	struct mm_struct *all[4];
	const char *wrong = NULL;
	int at;

	for (at = 0; at < ARRAY_SIZE(all); at++) {
		all[at] = mm_alloc();
		if (!all[at])
			wrong = "no memory";
	}
	wrong = wrong ?: make_file(CALCULATOR) ?: make_file(BROWSER) ?: make_file(TOOL);
	/* What was written has to be closed before it can be run. */
	flush_delayed_fput();
	wrong = wrong ?: x_fr2_only_a_whole_list_of_files_counts(all[0], all[1]);
	wrong = wrong ?: x_fr2_a_program_goes_by_the_name_of_the_file_it_is_run_from(all[0], all[1],
										     all[2], all[3]);
	for (at = 0; at < ARRAY_SIZE(all); at++)
		if (all[at])
			mmput(all[at]);
	pr_info("hosted_program_files: %s: %s\n", wrong ? "FAILED" : "PASSED",
		wrong ?: "each program goes by the name of its file, and what it runs too");
	complete(&done);
	return 0;
}

static int __init program_files_test(void)
{
	struct task_struct *task = kthread_run(files_run, NULL, "hosted_files");

	if (IS_ERR(task)) {
		pr_info("hosted_program_files: FAILED: no thread for it\n");
		return 0;
	}
	/* What it runs goes once the kernel has started. */
	wait_for_completion(&done);
	return 0;
}
late_initcall_sync(program_files_test);
