// SPDX-License-Identifier: GPL-2.0-only OR Apache-2.0
/*
 * x_nfr5_slabs_with_no_object_go_back_when_nobody_looks
 *
 * A cache has many objects, and all but a few are freed. Some slabs stay for its next objects with none in
 * them. Once nobody looks at the guest, only those that have an object are there, each object holds what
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

/* Whether the slab at `address`, where an object of `cache` was, is one of its yet. */
static bool __init is_there(struct kmem_cache *cache, void *address)
{
	struct slab *slab = virt_to_slab(address);

	return slab && READ_ONCE(slab->slab_cache) == cache;
}

/* How many of the places of objects that were freed are in slabs with none of those that stay. */
static unsigned long __init empty(struct kmem_cache *cache, void **places)
{
	unsigned long count = 0;
	unsigned int at, stays;

	for (at = 0; at < OBJECTS; at++) {
		if (!(at % STAYS) || !is_there(cache, places[at]))
			continue;
		for (stays = 0; stays < OBJECTS; stays += STAYS)
			if (virt_to_slab(places[stays]) == virt_to_slab(places[at]))
				break;
		count += stays >= OBJECTS;
	}
	return count;
}

static const char *__init slabs(struct kmem_cache *cache, void **objects, void **places)
{
	unsigned long before, after;
	unsigned int at;
	const char *wrong = NULL;

	for (at = 0; at < OBJECTS; at++) {
		objects[at] = kmem_cache_alloc(cache, GFP_KERNEL);
		if (!objects[at])
			return "there is no memory for the objects";
		memset(objects[at], at / STAYS + 1, SIZE);
		places[at] = objects[at];
	}
	for (at = 0; at < OBJECTS; at++)
		if (at % STAYS) {
			kmem_cache_free(cache, objects[at]);
			objects[at] = NULL;
		}
	before = empty(cache, places);
	hosted_slabs_let_go();
	after = empty(cache, places);
	pr_info("hosted_slabs: of the places of objects that went, %lu were in slabs with no object, and %lu after\n",
		before, after);
	if (!before || after)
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
	void **places = kcalloc(OBJECTS, sizeof(*places), GFP_KERNEL);
	const char *wrong = "there is no memory for the test";
	unsigned int at;

	if (cache && objects && places)
		wrong = slabs(cache, objects, places);
	for (at = 0; cache && objects && at < OBJECTS; at++)
		if (objects[at])
			kmem_cache_free(cache, objects[at]);
	kfree(objects);
	kfree(places);
	kmem_cache_destroy(cache);
	pr_info("hosted_slabs: %s: %s\n", wrong ? "FAILED" : "PASSED",
		wrong ?: "slabs with no object went back and the objects stayed");
	return 0;
}
late_initcall_sync(slabs_test);
