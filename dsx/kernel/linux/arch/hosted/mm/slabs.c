// SPDX-License-Identifier: GPL-2.0-only OR Apache-2.0
/*
 * What the slab allocator keeps for its next objects goes when nobody looks at the guest (let_go.c).
 *
 * Each processor keeps slabs and objects of each cache for itself, and each cache some slabs with nothing in
 * them, so that the next object costs little. After much work, as a start of the guest is, that is a good
 * part of all slabs, and at rest it stays: a cache gives it back as its processors ask for other objects,
 * and they ask for none. So the processors' slabs join the rest once, and those with no object in them are
 * free. No object moves, and a slab with one object stays.
 */

#include <linux/ktime.h>
#include <linux/list.h>
#include <linux/mm.h>
#include <linux/mutex.h>
#include <linux/printk.h>
#include <linux/rcupdate.h>
#include <linux/slab.h>
#include <linux/vmstat.h>

#include <asm/report.h>

#include "../../../mm/slab.h"

static unsigned long pages_of_slabs(void)
{
	return global_node_page_state_pages(NR_SLAB_RECLAIMABLE_B) +
	       global_node_page_state_pages(NR_SLAB_UNRECLAIMABLE_B);
}

/*
 * The cache after `last`, or the first for NULL, held so that it stays in the list. `last` is let go of. The
 * list's lock is not held between the two: a cache takes others to shrink, in the other order.
 */
static struct kmem_cache *next_cache(struct kmem_cache *last)
{
	struct kmem_cache *next, *ends = NULL;

	mutex_lock(&slab_mutex);
	next = last ? list_next_entry(last, list) : list_first_entry(&slab_caches, struct kmem_cache, list);
	/* Those that caches themselves are made of are there for good, and count nobody. */
	while (!list_entry_is_head(next, &slab_caches, list) && next->refcount <= 0)
		next = list_next_entry(next, list);
	if (list_entry_is_head(next, &slab_caches, list))
		next = NULL;
	else
		next->refcount++;
	if (last && last->refcount > 1)
		last->refcount--;
	else
		ends = last;
	mutex_unlock(&slab_mutex);
	/* Its owner was done with it meanwhile, and this one is the last that has it. */
	kmem_cache_destroy(ends);
	return next;
}

void hosted_slabs_let_go(void)
{
	unsigned long before = pages_of_slabs(), after;
	struct kmem_cache *cache = NULL;
	u64 start = ktime_get_ns();

	while ((cache = next_cache(cache))) {
		kmem_cache_shrink(cache);
		cond_resched();
	}
	/* The slabs of some are free only once nobody can still read them. */
	rcu_barrier();
	after = pages_of_slabs();
	pr_info("hosted_slabs: nobody looks: %lu KiB of slabs, and %lu KiB after those with no object went, in %llu us\n",
		before << (PAGE_SHIFT - 10), after << (PAGE_SHIFT - 10),
		(ktime_get_ns() - start) / NSEC_PER_USEC);
}
