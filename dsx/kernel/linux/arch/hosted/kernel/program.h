/* SPDX-License-Identifier: GPL-2.0-only OR Apache-2.0 */
#ifndef _HOSTED_KERNEL_PROGRAM_H
#define _HOSTED_KERNEL_PROGRAM_H

#include <linux/fs.h>
#include <linux/refcount.h>

/* The longest name, in bytes: that of any file. */
#define HOSTED_NAME_LONGEST	255

struct hosted_program_name {
	refcount_t users;
	unsigned int length;
	char text[];
};

/* A name of `text`, held, or why there is none. */
struct hosted_program_name *hosted_program_name_new(const char *text);
/* Either may be given NULL. */
struct hosted_program_name *hosted_program_name_get(struct hosted_program_name *name);
void hosted_program_name_put(struct hosted_program_name *name);

/* The most files that have names. */
#define HOSTED_NAMED_FILES_MOST	4096

struct hosted_named_files;
/* A list that is being said (kernel/program_files.c), and what is said of it. */
struct hosted_named_files *hosted_named_files_new(void);
int hosted_named_files_add(struct hosted_named_files *said, const struct inode *inode,
			   const char *text);
int hosted_named_files_end(struct hosted_named_files *said);
void hosted_named_files_free(struct hosted_named_files *said);
extern const struct file_operations hosted_named_files_operations;

/*
 * What the running process writes about its next child or its own next program, without the line's end.
 * `by_root`: root gave it the file to write.
 */
int hosted_program_say(const char *text, bool by_root);

#endif
