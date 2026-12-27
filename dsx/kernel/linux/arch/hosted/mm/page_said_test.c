// SPDX-License-Identifier: GPL-2.0-only OR Apache-2.0
/*
 * What is known of a page of a program's, in a kernel made to be tested. A program that finds a page without what
 * it wrote writes the page's address to /proc/hosted_page, eight bytes, and the kernel says in its log what its
 * tables have there, what it reads there itself, and what the host knows: where it has the page, and what was done
 * to it last. So a failure that comes once in many thousand copies says how it came about
 * (dsx/kernel/linux/tests/traced.c).
 */

#include <linux/init.h>
#include <linux/minmax.h>
#include <linux/mm.h>
#include <linux/pagewalk.h>
#include <linux/proc_fs.h>
#include <linux/sched.h>
#include <linux/sizes.h>
#include <linux/slab.h>
#include <linux/uaccess.h>

#include <asm/host.h>
#include <asm/own.h>

/* What the host says at most, and how much of it goes into one line of the log. */
#define SAID	SZ_64K
#define LINE	800

/* What the tables have at `address`. Returns where the page is in the kernel's memory, or -1 for none. */
static unsigned long say_tables(struct mm_struct *mm, unsigned long address)
{
	struct vm_area_struct *vma;
	struct folio_walk walk;
	struct folio *folio;
	unsigned long at = -1UL;

	mmap_read_lock(mm);
	vma = vma_lookup(mm, address);
	folio = vma ? folio_walk_start(&walk, vma, address, 0) : NULL;
	if (folio) {
		at = page_to_pfn(walk.page) << PAGE_SHIFT;
		pr_info("hosted_page: %#lx of %s[%d] is the page at %#lx: entry %#lx, held %d times, mapped %d times, exclusive %d, in a process's memory %d\n",
			address, current->comm, task_pid_nr(current), at,
			walk.level == FW_LEVEL_PTE ? pte_val(ptep_get(walk.ptep)) : 0UL,
			folio_ref_count(folio), folio_mapcount(folio),
			folio_test_anon(folio) && PageAnonExclusive(walk.page),
			hosted_page_elsewhere(page_to_virt(walk.page)));
		folio_walk_end(&walk, vma);
	} else {
		pr_info("hosted_page: %#lx of %s[%d] is no page in the tables\n", address, current->comm,
			task_pid_nr(current));
	}
	mmap_read_unlock(mm);
	return at;
}

static ssize_t page_write(struct file *file, const char __user *from, size_t length, loff_t *position)
{
	struct mm_struct *mm = current->mm;
	unsigned long address, at, said, next, words[2] = {};
	char *text;

	if (length != sizeof(address) || copy_from_user(&address, from, sizeof(address)))
		return -EINVAL;
	text = kvmalloc(SAID, GFP_KERNEL);
	if (!text)
		return -ENOMEM;
	at = say_tables(mm, address & PAGE_MASK);
	/* The host first: what the kernel reads may bring the page. */
	said = at == -1UL ? 0 : hosted_host->page_said(mm->context.space, address & PAGE_MASK, at, text, SAID);
	for (next = 0; next < said; next += LINE)
		pr_info("hosted_page: %.*s\n", (int)min(said - next, (unsigned long)LINE), text + next);
	kvfree(text);
	if (copy_from_user(words, (const void __user *)(address & PAGE_MASK), sizeof(words)))
		pr_info("hosted_page: the kernel cannot read it\n");
	else
		pr_info("hosted_page: the kernel reads %#lx and %#lx at its beginning\n", words[0], words[1]);
	return length;
}

static const struct proc_ops page_ops = {
	.proc_write	= page_write,
	.proc_lseek	= noop_llseek,
};

static int __init page_said_init(void)
{
	return proc_create("hosted_page", 0222, NULL, &page_ops) ? 0 : -ENOMEM;
}
late_initcall(page_said_init);
