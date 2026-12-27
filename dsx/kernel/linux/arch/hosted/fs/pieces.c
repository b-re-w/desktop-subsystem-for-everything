// SPDX-License-Identifier: GPL-2.0-only OR Apache-2.0
/*
 * Files of the host whose pages the kernel uses as they are in the host's cache.
 *
 * The host shows the pages 64 KiB at a time (places.c), when the first of them is asked for, and
 * they stay shown until the file is not used any more: nobody says when the last use of one is
 * over, and the memory is the host's cache, which it takes back without asking. What stays is the
 * records of the pages.
 *
 * What a file holds may come to the host's disk only once somebody asks for it, a piece at a time
 * (file_comes). Whoever needs a piece that is not there sleeps until the host says that it came or that it
 * does not (HOSTED_IRQ_PIECES), and can be ended meanwhile. It has no lock of the file's then, so nobody
 * else waits for that piece who does not need it. A program's page fault has the lock of its address space,
 * which every other thread of it may need: the fault ends without the piece, lets go of the lock, waits,
 * and is made once more, as for a page of any file that has to be read first.
 *
 * Such a piece may also go again (pieces_go), when the host wants the room. Whoever finds a piece uses it between
 * dax_read_lock() and dax_read_unlock(), or for a fault until its end, and that is counted (SRCU). A piece that
 * is to go is marked, and once all who may have found it before are done it is taken from every program that
 * has it and from the kernel's records of the files. Whoever finds it marked meanwhile takes the mark away and
 * uses it: the piece stays, and nobody waits for one that goes.
 */

#define pr_fmt(fmt) "hosted_file: " fmt

#include <linux/atomic.h>
#include <linux/dax.h>
#include <linux/err.h>
#include <linux/file.h>
#include <linux/fs.h>
#include <linux/magic.h>
#include <linux/minmax.h>
#include <linux/math64.h>
#include <linux/mm.h>
#include <linux/pagemap.h>
#include <linux/printk.h>
#include <linux/sched/signal.h>
#include <linux/slab.h>
#include <linux/srcu.h>
#include <linux/timekeeping.h>
#include <linux/wait.h>

#include <asm/host.h>
#include <asm/spent.h>
#include <asm/tlbflush.h>

#include "dax-offsets.h"
#include "pieces.h"
#include "places.h"

/* How often the host said that a piece came or did not, and who waits for the next time. */
static atomic_t pieces_told;
static DECLARE_WAIT_QUEUE_HEAD(pieces_wait);

void hosted_pieces_interrupt(void)
{
	atomic_inc(&pieces_told);
	wake_up_all(&pieces_wait);
}

/* On the word of a piece in `shown`: it is to go, and a program used it today. */
#define GOES	XA_MARK_1
#define USED	XA_MARK_2

/* The files that come, by their numbers. */
static DEFINE_XARRAY_ALLOC(coming);
/* Which piece is in each place, of such a file: the file's number and the piece's. */
static DEFINE_XARRAY(placed);
#define FILE_SHIFT	32

/* Who uses pieces of such files that they found. */
DEFINE_STATIC_SRCU(uses);

static void use_begin(void)
{
	struct thread_struct *thread = &current->thread;

	if (!thread->pieces_uses++)
		thread->pieces_count = srcu_read_lock(&uses);
}

static void use_end(void)
{
	struct thread_struct *thread = &current->thread;

	if (!--thread->pieces_uses)
		srcu_read_unlock(&uses, thread->pieces_count);
}

/* What a task that handles a fault found missing, and asked for. */
struct pieces_wanted {
	struct pieces *pieces;
	u64 at, length;
	unsigned long asked;
};

/* Whether these bytes are there: 1, or 0 when some are asked for now, or an error. */
static int pieces_look(struct pieces *pieces, u64 at, u64 length, unsigned long *asked)
{
	u64 began = hosted_spent_now();
	long ready = hosted_host->file_ready(pieces->open, at, length, asked);

	if (ready > 1)
		hosted_spent_compared(ready - 1, began);
	return ready > 0 ? 1 : ready;
}

static int pieces_await(struct pieces *pieces, u64 at, u64 length, unsigned long asked)
{
	might_sleep();
	for (;;) {
		/* Read before the host looks at the file: what it tells of later is counted after this. */
		int told = atomic_read_acquire(&pieces_told);
		int ready = pieces_look(pieces, at, length, &asked);

		if (ready)
			return ready < 0 ? ready : 0;
		if (wait_event_killable(pieces_wait, atomic_read(&pieces_told) != told))
			return -EINTR;
	}
}

int pieces_ready(struct pieces *pieces, u64 at, u64 length)
{
	return pieces->come ? pieces_await(pieces, at, length, 0) : 0;
}

int pieces_use(struct pieces *pieces, u64 at, u64 length)
{
	unsigned long asked = 0;
	int ready;

	if (!pieces->come)
		return 0;
	use_begin();
	ready = pieces_look(pieces, at, length, &asked);
	if (ready > 0)
		return 0;
	use_end();
	return ready ?: -EAGAIN;
}

void pieces_use_end(struct pieces *pieces)
{
	if (pieces->come)
		use_end();
}

/*
 * As pieces_ready(), for a task that began to use pieces. One that has none yet does not count as a user while it
 * waits, which may be long. Two uses are a fault's, which has not found any either. With three it is a fault as the
 * task copies from a piece, which stays its own.
 */
static int pieces_ready_in_use(struct pieces *pieces, u64 at, u64 length)
{
	struct thread_struct *thread = &current->thread;
	bool rests = thread->pieces_uses <= 2;
	int error;

	if (rests)
		srcu_read_unlock(&uses, thread->pieces_count);
	error = pieces_ready(pieces, at, length);
	if (rests)
		thread->pieces_count = srcu_read_lock(&uses);
	return error;
}

int pieces_come(struct pieces *pieces)
{
	int error = xa_alloc(&coming, &pieces->id, pieces, xa_limit_31b, GFP_KERNEL);

	pieces->come = !error;
	return error;
}

/* A program used the piece, which is told once a day. `ends` says that it had it in its memory and ends. */
static void piece_note(struct pieces *pieces, unsigned long number, bool ends)
{
	u32 day = div_u64(ktime_get_real_seconds(), 86400);

	if (READ_ONCE(pieces->day) != day) {
		mutex_lock(&pieces->showing);
		if (pieces->day != day) {
			unsigned long at;
			void *entry;

			xa_for_each_marked(&pieces->shown, at, entry, USED)
				xa_clear_mark(&pieces->shown, at, USED);
			WRITE_ONCE(pieces->day, day);
		}
		mutex_unlock(&pieces->showing);
	}
	if (xa_get_mark(&pieces->shown, number, USED))
		return;
	xa_set_mark(&pieces->shown, number, USED);
	hosted_host->file_used(pieces->open, number, ends);
}

void pieces_start(struct pieces *pieces, unsigned long open, unsigned long pages,
		  const char *name)
{
	pieces->open = open;
	pieces->pages = pages;
	pieces->name = name;
	pieces->come = false;
	pieces->day = 0;
	xa_init(&pieces->shown);
	mutex_init(&pieces->showing);
}

/* Has the host show piece `number`, and returns its place, or an error. */
static long piece_show(struct pieces *pieces, unsigned long number)
{
	long place = place_take();
	long shown;
	int error;

	if (place < 0) {
		pr_err_ratelimited("%s: no place to show bytes %lu to %lu of its file in: %ld\n",
				   pieces->name, number << PIECE_SHIFT,
				   (number + 1) << PIECE_SHIFT, place);
		return place;
	}
	shown = hosted_host->file_show(pieces->open, (unsigned long)pieces,
				       number << PIECE_SHIFT, place_at(place), false);
	if (shown <= 0) {
		pr_err_ratelimited("%s: the host does not show bytes %lu to %lu of its file: %ld\n",
				   pieces->name, number << PIECE_SHIFT,
				   (number + 1) << PIECE_SHIFT, shown);
		place_give(place);
		return shown ?: -EIO;
	}
	error = -EIO;
	/* Less than the file had when it was opened: somebody else made it shorter. */
	if (shown >> PAGE_SHIFT >= min(PIECE_PAGES, pieces->pages - number * PIECE_PAGES))
		error = pieces->come ? xa_err(xa_store(&placed, place, xa_mk_value((unsigned long)pieces->id << FILE_SHIFT |
										   number), GFP_NOFS)) : 0;
	else
		pr_err_ratelimited("%s: the host shows %ld bytes from byte %lu of its file, fewer than it had there\n",
				   pieces->name, shown, number << PIECE_SHIFT);
	if (!error)
		error = xa_err(xa_store(&pieces->shown, number, xa_mk_value(place), GFP_NOFS));
	if (error) {
		if (pieces->come)
			xa_erase(&placed, place);
		hosted_host->file_hide(place_at(place));
		place_give(place);
		return error;
	}
	return place;
}

/* Where the piece is shown, or -ENOENT. One that is to go stays, as somebody uses it. */
static long piece_known(struct pieces *pieces, unsigned long number)
{
	void *entry = xa_load(&pieces->shown, number);

	if (entry && pieces->come && xa_get_mark(&pieces->shown, number, GOES)) {
		mutex_lock(&pieces->showing);
		entry = xa_load(&pieces->shown, number);
		if (entry)
			xa_clear_mark(&pieces->shown, number, GOES);
		mutex_unlock(&pieces->showing);
	}
	return entry ? xa_to_value(entry) : -ENOENT;
}

/* Has a piece of a file that comes be there, or says that a fault is to wait for it (-EAGAIN). */
static int piece_come(struct pieces *pieces, u64 at, u64 length)
{
	struct pieces_wanted *wanted = current->thread.pieces_wanted;
	unsigned long asked = 0;
	int ready;

	if (!wanted)
		return pieces_ready_in_use(pieces, at, length);
	ready = pieces_look(pieces, at, length, &asked);
	if (ready)
		return min(ready, 0);
	*wanted = (struct pieces_wanted){ pieces, at, length, asked };
	return -EAGAIN;
}

static long piece_place(struct pieces *pieces, unsigned long number)
{
	u64 at = (u64)number << PIECE_SHIFT;
	u64 length = min((u64)SZ_64K, ((u64)pieces->pages << PAGE_SHIFT) - at);

	for (;;) {
		long place = piece_known(pieces, number);
		unsigned long asked = 0;
		bool is_new;
		int ready = 1;

		if (place != -ENOENT)
			return place;
		if (pieces->come) {
			int error = piece_come(pieces, at, length);

			if (error)
				return error;
		}
		mutex_lock(&pieces->showing);
		/* It may have gone since it came, and goes only with this lock held. */
		is_new = !xa_load(&pieces->shown, number);
		if (is_new && pieces->come)
			ready = pieces_look(pieces, at, length, &asked);
		if (is_new && ready > 0)
			place = piece_show(pieces, number);
		mutex_unlock(&pieces->showing);
		if (ready < 0)
			return ready;
		if (!is_new || !ready)
			continue;
		if (place >= 0 && pieces->come)
			piece_note(pieces, number, false);
		return place;
	}
}

long pieces_access(struct pieces *pieces, pgoff_t page, void **address, unsigned long *pfn)
{
	unsigned long within = page % PIECE_PAGES;
	unsigned long at;
	long place;

	if (page >= pieces->pages)
		return -ERANGE;
	place = piece_place(pieces, page / PIECE_PAGES);
	if (place < 0)
		return place;
	at = place_at(place) + (within << PAGE_SHIFT);
	if (address)
		*address = __va(at);
	if (pfn)
		*pfn = at >> PAGE_SHIFT;
	return min(PIECE_PAGES - within, pieces->pages - page);
}

void pieces_end(struct pieces *pieces)
{
	unsigned long number;
	void *entry;

	xa_for_each(&pieces->shown, number, entry) {
		if (pieces->come)
			xa_erase(&placed, xa_to_value(entry));
		hosted_host->file_hide(place_at(xa_to_value(entry)));
		place_give(xa_to_value(entry));
	}
	xa_destroy(&pieces->shown);
	if (pieces->come)
		xa_erase(&coming, pieces->id);
}

/* What the page `pfn` is of: the file, which is there as long as somebody has its page, and the piece. */
static struct pieces *piece_of(unsigned long pfn, unsigned long *number)
{
	unsigned long at = pfn << PAGE_SHIFT, first = place_at(0);
	void *entry = at >= first ? xa_load(&placed, (at - first) >> PIECE_SHIFT) : NULL;

	if (!entry)
		return NULL;
	*number = xa_to_value(entry) & ((1UL << FILE_SHIFT) - 1);
	return xa_load(&coming, xa_to_value(entry) >> FILE_SHIFT);
}

/* How much of a mapping is looked at for a page that the program used: it used another part of the file then. */
#define LOOKED_AT	(2UL << 20)

/*
 * A program had files in its memory. One page of each mapping says which package the file is of: the host lays
 * a package's files together, and no two in one piece.
 */
void hosted_pieces_exit(struct mm_struct *mm)
{
	struct vm_area_struct *vma;
	VMA_ITERATOR(all, mm, 0);

	if (xa_empty(&coming))
		return;
	mmap_read_lock(mm);
	for_each_vma(all, vma) {
		unsigned long at = vma->vm_start, end = min(vma->vm_end, at + LOOKED_AT), number;
		struct pieces *pieces = NULL;

		if (!vma->vm_file || !IS_DAX(file_inode(vma->vm_file)))
			continue;
		for (; at < end && !pieces; at += PAGE_SIZE) {
			unsigned long pfn = hosted_page_number(mm, at);

			pieces = pfn ? piece_of(pfn, &number) : NULL;
		}
		if (pieces)
			piece_note(pieces, number, true);
	}
	mmap_read_unlock(mm);
}

#ifdef CONFIG_FS_DAX
/* As upstream's, for whoever finds a page of a device to use it until the other (--wrap in the Makefile). */
int __real_dax_read_lock(void);
int __wrap_dax_read_lock(void);
int __wrap_dax_read_lock(void)
{
	use_begin();
	return __real_dax_read_lock();
}

void __real_dax_read_unlock(int id);
void __wrap_dax_read_unlock(int id);
void __wrap_dax_read_unlock(int id)
{
	__real_dax_read_unlock(id);
	use_end();
}

static bool piece_goes(unsigned long pfn)
{
	unsigned long number;
	struct pieces *pieces = piece_of(pfn, &number);

	return pieces && xa_get_mark(&pieces->shown, number, GOES);
}

/*
 * The kernel counts in a page's record how many files have it (`share`), but keeps there which page it is of the
 * file while only one does (`index`), and leaves that behind as the file goes. The count would then be of files
 * that there are not. Nothing asks for that number of a page that a file is about to lose.
 */
static void entry_ends(struct address_space *mapping, unsigned long bits)
{
	struct folio *folio;

	if (bits & (DAX_ENTRY_ZERO | DAX_ENTRY_EMPTY))
		return;
	folio = page_folio(pfn_to_page(bits >> DAX_ENTRY_SHIFT));
	if (folio->mapping == mapping)
		folio->index = 0;
}

/* An inode loses all its pages, as it goes (--wrap in the Makefile). */
void __real_dax_break_layout_final(struct inode *inode);
void __wrap_dax_break_layout_final(struct inode *inode);
void __wrap_dax_break_layout_final(struct inode *inode)
{
	struct address_space *mapping = inode->i_mapping;
	unsigned long index;
	void *entry;

	xa_for_each(&mapping->i_pages, index, entry)
		if (xa_is_value(entry))
			entry_ends(mapping, xa_to_value(entry));
	__real_dax_break_layout_final(inode);
}

/* Takes the pages of pieces that are to go from a file, and from every program that has them by it. */
static void file_leaves(struct address_space *mapping)
{
	unsigned long index;
	void *entry;

	/* Who brings a page into the file, or into a program's memory, has the lock shared. The piece stays then. */
	if (!down_write_trylock(&mapping->invalidate_lock))
		return;
	xa_for_each(&mapping->i_pages, index, entry) {
		unsigned long bits, pfn;

		if (!xa_is_value(entry))
			continue;
		bits = xa_to_value(entry);
		pfn = bits >> DAX_ENTRY_SHIFT;
		if (bits & (DAX_ENTRY_ZERO | DAX_ENTRY_EMPTY) || !piece_goes(pfn))
			continue;
		unmap_mapping_pages(mapping, index, 1, false);
		/* Somebody reads or writes it for another, or a pipe has it. */
		if (!page_ref_count(pfn_to_page(pfn))) {
			entry_ends(mapping, bits);
			dax_delete_mapping_entry(mapping, index);
		}
		cond_resched();
	}
	up_write(&mapping->invalidate_lock);
}

static void files_leave(struct super_block *sb, void *nothing)
{
	struct inode *inode, *before = NULL;

	if (!sb_rdonly(sb))
		return;
	spin_lock(&sb->s_inode_list_lock);
	list_for_each_entry(inode, &sb->s_inodes, i_sb_list) {
		spin_lock(&inode->i_lock);
		if ((inode->i_state & (I_FREEING | I_WILL_FREE | I_NEW)) || !IS_DAX(inode) ||
		    mapping_empty(inode->i_mapping)) {
			spin_unlock(&inode->i_lock);
			continue;
		}
		__iget(inode);
		spin_unlock(&inode->i_lock);
		spin_unlock(&sb->s_inode_list_lock);
		file_leaves(inode->i_mapping);
		/* The one before is what the list goes on from until here. */
		iput(before);
		before = inode;
		cond_resched();
		spin_lock(&sb->s_inode_list_lock);
	}
	spin_unlock(&sb->s_inode_list_lock);
	iput(before);
}

/* Whether no file and no program has a page of the piece in place `place`. */
static bool place_rests(unsigned long place)
{
	struct page *page = pfn_to_page(PHYS_PFN(place_at(place)));
	unsigned long at;

	for (at = 0; at < PIECE_PAGES; at++, page++) {
		struct folio *folio = page_folio(page);

		if (page_ref_count(page) || folio_mapped(folio) || folio->mapping || folio->share)
			return false;
	}
	return true;
}

static bool place_mapped(unsigned long place)
{
	struct page *page = pfn_to_page(PHYS_PFN(place_at(place)));
	unsigned long at;

	for (at = 0; at < PIECE_PAGES; at++)
		if (folio_mapped(page_folio(page + at)))
			return true;
	return false;
}

/* Has the piece go if it is marked still and at rest, and tells the host. */
static void piece_go(struct pieces *pieces, unsigned long number)
{
	void *entry;
	bool gone;

	mutex_lock(&pieces->showing);
	entry = xa_load(&pieces->shown, number);
	gone = !entry || (xa_get_mark(&pieces->shown, number, GOES) && place_rests(xa_to_value(entry)));
	if (entry && gone) {
		xa_erase(&pieces->shown, number);
		xa_erase(&placed, xa_to_value(entry));
		hosted_host->file_hide(place_at(xa_to_value(entry)));
		place_give(xa_to_value(entry));
	} else if (entry) {
		xa_clear_mark(&pieces->shown, number, GOES);
	}
	/* With the lock held: whoever wants the piece next asks the host after this. */
	hosted_host->file_left(pieces->open, number, gone);
	mutex_unlock(&pieces->showing);
}

#define GO_TOGETHER	64

void pieces_go(struct pieces *pieces)
{
	unsigned long *numbers;
	long count, at;

	if (!pieces->come)
		return;
	numbers = kmalloc_array(GO_TOGETHER, sizeof(*numbers), GFP_KERNEL | __GFP_NOFAIL);
	while ((count = hosted_host->file_goes(pieces->open, numbers, GO_TOGETHER)) > 0) {
		bool any = false;

		for (at = 0; at < count; at++) {
			unsigned long number = numbers[at] & ~HOSTED_PIECE_UNUSED;
			void *entry;

			mutex_lock(&pieces->showing);
			entry = xa_load(&pieces->shown, number);
			if (entry && !(numbers[at] & HOSTED_PIECE_UNUSED && place_mapped(xa_to_value(entry)))) {
				xa_set_mark(&pieces->shown, number, GOES);
				any = true;
			}
			mutex_unlock(&pieces->showing);
		}
		if (any) {
			synchronize_srcu(&uses);
			iterate_supers(files_leave, NULL);
		}
		for (at = 0; at < count; at++)
			piece_go(pieces, numbers[at] & ~HOSTED_PIECE_UNUSED);
	}
	kfree(numbers);
}

/*
 * A program's page fault in a file whose file system uses the host's own pages (--wrap in the Makefile). The
 * first time it does not wait for a piece with the locks it has. It holds the program's file instead, and with it
 * the mount and the disk, for as long as it waits.
 */
vm_fault_t __real_dax_iomap_fault(struct vm_fault *vmf, unsigned int order, unsigned long *pfn, int *error,
				  const struct iomap_ops *operations);
vm_fault_t __wrap_dax_iomap_fault(struct vm_fault *vmf, unsigned int order, unsigned long *pfn, int *error,
				  const struct iomap_ops *operations);

/*
 * The fault, during which no piece that it finds goes. A file system that is written holds the lock already, by
 * which a page is not taken from a file as it comes into it. EROFS never takes one away, and does not.
 */
static vm_fault_t fault_in_use(struct vm_fault *vmf, unsigned int order, unsigned long *pfn, int *error,
			       const struct iomap_ops *operations)
{
	struct address_space *mapping = vmf->vma->vm_file->f_mapping;
	bool locks = mapping->host->i_sb->s_magic == EROFS_SUPER_MAGIC_V1;
	vm_fault_t fault;

	if (locks)
		filemap_invalidate_lock_shared(mapping);
	use_begin();
	fault = __real_dax_iomap_fault(vmf, order, pfn, error, operations);
	use_end();
	if (locks)
		filemap_invalidate_unlock_shared(mapping);
	return fault;
}

vm_fault_t __wrap_dax_iomap_fault(struct vm_fault *vmf, unsigned int order, unsigned long *pfn, int *error,
				  const struct iomap_ops *operations)
{
	struct pieces_wanted wanted = {}, *before = current->thread.pieces_wanted;
	unsigned int flags = vmf->flags;
	struct file *file;
	vm_fault_t fault;

	if (!fault_flag_allow_retry_first(flags) || flags & FAULT_FLAG_RETRY_NOWAIT)
		return fault_in_use(vmf, order, pfn, error, operations);
	current->thread.pieces_wanted = &wanted;
	fault = fault_in_use(vmf, order, pfn, error, operations);
	current->thread.pieces_wanted = before;
	if (!wanted.pieces || !(fault & VM_FAULT_ERROR))
		return fault;
	file = get_file(vmf->vma->vm_file);
	release_fault_lock(vmf);
	/* When it does not come the fault that is made next asks once more, and says so then. */
	pieces_await(wanted.pieces, wanted.at, wanted.length, wanted.asked);
	fput(file);
	return VM_FAULT_RETRY;
}
#else
void pieces_go(struct pieces *pieces)
{
}
#endif
