// SPDX-License-Identifier: GPL-2.0-only OR Apache-2.0
/*
 * x_nfr5_slabs_with_no_object_go_back_when_nobody_looks
 *
 * A cache has many objects, and all but one in each few slabs are freed. Its slabs stay for its next
 * objects. Once nobody looks at the guest, only those that have an object are there, each object holds what
 * it did, and the cache goes on.
 */

#include <linux/init.h>
#include <linux/mm.h>
#include <linux/printk.h>
#include <linux/sizes.h>
#include <linux/slab.h>

#include <asm/report.h>

#include "../../../mm/slab.h"

#define OBJECTS	2048
#define SIZE	1000
/* One of so many stays, which is more than a slab has. */
#define STAYS	256

static unsigned long __init slabs_of(struct kmem_cache *cache)
{
	struct slabinfo has = {};

	mutex_lock(&slab_mutex);
	get_slabinfo(cache, &has);
	mutex_unlock(&slab_mutex);
	return has.num_slabs;
}

static const char *__init slabs(struct kmem_cache *cache, void **objects)
{
	unsigned long full, before, after;
	unsigned int at;
	const char *wrong = NULL;

	for (at = 0; at < OBJECTS; at++) {
		objects[at] = kmem_cache_alloc(cache, GFP_KERNEL);
		if (!objects[at])
			return "there is no memory for the objects";
		memset(objects[at], at / STAYS + 1, SIZE);
	}
	full = slabs_of(cache);
	for (at = 0; at < OBJECTS; at++)
		if (at % STAYS) {
			kmem_cache_free(cache, objects[at]);
			objects[at] = NULL;
		}
	before = slabs_of(cache);
	hosted_slabs_let_go();
	after = slabs_of(cache);
	pr_info("hosted_slabs: the cache had %lu slabs, %lu with few objects, and %lu after\n", full,
		before, after);
	if (!before || after > OBJECTS / STAYS)
		wrong = "slabs with no object stayed";
	for (at = 0; at < OBJECTS; at += STAYS)
		if (memchr_inv(objects[at], at / STAYS + 1, SIZE))
			wrong = "an object lost what it held";
	objects[1] = kmem_cache_alloc(cache, GFP_KERNEL);
	if (!objects[1])
		wrong = "the cache makes no more objects";
	return wrong;
}

static int __init slabs_test(void)
{
	/* No other cache's objects are among them. */
	struct kmem_cache *cache = kmem_cache_create("hosted_slabs", SIZE, 0, SLAB_NO_MERGE, NULL);
	void **objects = kcalloc(OBJECTS, sizeof(*objects), GFP_KERNEL);
	const char *wrong = "there is no memory for the test";
	unsigned int at;

	if (cache && objects)
		wrong = slabs(cache, objects);
	for (at = 0; cache && objects && at < OBJECTS; at++)
		if (objects[at])
			kmem_cache_free(cache, objects[at]);
	kfree(objects);
	kmem_cache_destroy(cache);
	pr_info("hosted_slabs: %s: %s\n", wrong ? "FAILED" : "PASSED",
		wrong ?: "slabs with no object went back and the objects stayed");
	return 0;
}
late_initcall_sync(slabs_test);
