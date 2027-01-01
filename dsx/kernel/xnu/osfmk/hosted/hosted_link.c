/* SPDX-License-Identifier: Apache-2.0 */
/*
 * Connections from a program of the guest to one of the host, which the host names to this kernel. The
 * device /dev/hostlink gives each that opens it a stream of its own:
 *
 *   ioctl(fd, HOSTLINK_CONNECT, &name)   connects it, and waits until the host's program answered
 *   read, write, select, poll, kevent    as with a socket: 0 bytes are the end, and EPIPE a gone program
 *
 * The bytes that wait in either direction are with the host, in this process, and are copied once between
 * there and the program. The host keeps so many of them at most, so a side that does not read holds up
 * the one that writes to it. It interrupts when a connection is in another state, and whoever waits looks
 * again then.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/conf.h>
#include <sys/errno.h>
#include <sys/fcntl.h>
#include <sys/ioccom.h>
#include <sys/kernel.h>
#include <sys/malloc.h>
#include <sys/proc.h>
#include <sys/select.h>
#include <sys/uio.h>
#include <sys/vnode.h>
#include <miscfs/devfs/devfs.h>
#include <kern/kalloc.h>
#include <kern/locks.h>
#include <kern/thread_call.h>
#include <libkern/libkern.h>
#include <stdbool.h>
#include <string.h>

#include "host_table.h"
#include "hosted.h"

/* A connection's name, filled up with zeros. */
struct hostlink_name {
	char name[64];
};
#define HOSTLINK_CONNECT        _IOW('L', 1, struct hostlink_name)

/* How many may be open at once, and how many bytes go through the kernel's memory at a time. */
#define LINKS                   256
#define PART                    4096

struct hostlink {
	bool taken;             /* by whoever has the device open; under links_lock */
	unsigned long number;   /* the host's, 0 before it is connected */
	lck_mtx_t lock;         /* for the calls to the host about it, and what waits below */
	struct selinfo reads, writes;
};

static LCK_GRP_DECLARE(links_group, "hostlink");
static LCK_MTX_DECLARE(links_lock, &links_group);
/* Each is made by the first who gets its place, and kept for the next. */
static struct hostlink *links[LINKS];
static int links_major;
static thread_call_t news_call;

static struct hostlink *
link_of(dev_t dev)
{
	return minor(dev) < LINKS ? links[minor(dev)] : NULL;
}

static unsigned long
state_of(const struct hostlink *link)
{
	return link->number == 0 ? 0 : hosted_table->link_state(link->number);
}

/* devfs asks for the number of a new one as the device is opened, and says when nobody has it any more. */
static int
link_clone(dev_t dev, int action)
{
	int place = -1;

	lck_mtx_lock(&links_lock);
	if (action == DEVFS_CLONE_ALLOC) {
		for (int i = 0; i < LINKS && place < 0; i++) {
			if (links[i] == NULL) {
				links[i] = kalloc_type(struct hostlink, Z_WAITOK | Z_ZERO);
				lck_mtx_init(&links[i]->lock, &links_group, LCK_ATTR_NULL);
			}
			if (!links[i]->taken) {
				links[i]->taken = true;
				place = i;
			}
		}
	} else if (action == DEVFS_CLONE_FREE && link_of(dev) != NULL) {
		link_of(dev)->taken = false;
		place = 0;
	}
	lck_mtx_unlock(&links_lock);
	return place;
}

static int
link_open(dev_t dev, __unused int flags, __unused int type, __unused struct proc *process)
{
	return link_of(dev) == NULL ? ENXIO : 0;
}

static int
link_close(dev_t dev, __unused int flags, __unused int type, __unused struct proc *process)
{
	struct hostlink *link = link_of(dev);

	lck_mtx_lock(&link->lock);
	if (link->number != 0) {
		hosted_table->link_close(link->number);
		link->number = 0;
	}
	selthreadclear(&link->reads);
	selthreadclear(&link->writes);
	lck_mtx_unlock(&link->lock);
	return 0;
}

/* Waits, with the lock, until the host has news of the connection or a signal comes. */
static int
wait_for_news(struct hostlink *link)
{
	return msleep(link, &link->lock, PSOCK | PCATCH, "hostlink", NULL);
}

static int
link_connect(struct hostlink *link, const struct hostlink_name *wanted)
{
	const size_t length = strnlen(wanted->name, sizeof(wanted->name));
	unsigned long state;
	long number;
	int error = 0;

	lck_mtx_lock(&link->lock);
	if (link->number != 0) {
		lck_mtx_unlock(&link->lock);
		return EISCONN;
	}
	number = hosted_table->link_open(wanted->name, length);
	if (number < 0) {
		lck_mtx_unlock(&link->lock);
		return ENOENT;
	}
	link->number = (unsigned long)number;
	while (((state = state_of(link)) & (HOSTED_LINK_MADE | HOSTED_LINK_ENDED)) == 0 && error == 0) {
		error = wait_for_news(link);
	}
	if (error == 0 && !(state & HOSTED_LINK_MADE)) {
		error = ECONNREFUSED;
	}
	if (error != 0) {
		hosted_table->link_close(link->number);
		link->number = 0;
	}
	lck_mtx_unlock(&link->lock);
	return error;
}

static int
link_ioctl(dev_t dev, u_long command, caddr_t data, __unused int flags, __unused struct proc *process)
{
	switch (command) {
	case HOSTLINK_CONNECT:
		return link_connect(link_of(dev), (const struct hostlink_name *)(void *)data);
	case FIONBIO:
	case FIOASYNC:
		/* The file says so to each call. */
		return 0;
	default:
		return ENOTTY;
	}
}

static int
link_read(dev_t dev, struct uio *uio, int flags)
{
	struct hostlink *link = link_of(dev);
	char *part = kalloc_data(PART, Z_WAITOK);
	bool some = false;
	int error = 0;

	while (error == 0 && uio_resid(uio) > 0) {
		const void *from;
		unsigned long length = 0;

		lck_mtx_lock(&link->lock);
		for (;;) {
			from = link->number == 0 ? NULL : hosted_table->link_waiting(link->number, &length);
			if (length != 0 || some) {
				break;
			}
			if (link->number == 0) {
				error = ENOTCONN;
			} else if (state_of(link) & HOSTED_LINK_ENDED) {
				/* What came before the end may have come since. */
				from = hosted_table->link_waiting(link->number, &length);
				break;
			} else if (flags & IO_NDELAY) {
				error = EWOULDBLOCK;
			} else {
				error = wait_for_news(link);
			}
			if (error != 0) {
				break;
			}
		}
		length = MIN(MIN(length, PART), (unsigned long)uio_resid(uio));
		if (error == 0 && length != 0) {
			memcpy(part, from, length);
			hosted_table->link_taken(link->number, length);
		}
		lck_mtx_unlock(&link->lock);
		if (error != 0 || length == 0) {
			break;
		}
		some = true;
		error = uiomove(part, (int)length, uio);
	}
	kfree_data(part, PART);
	return error;
}

static int
link_write(dev_t dev, struct uio *uio, int flags)
{
	struct hostlink *link = link_of(dev);
	char *part = kalloc_data(PART, Z_WAITOK);
	bool some = false;
	int error = 0;

	while (error == 0 && uio_resid(uio) > 0) {
		unsigned long length = MIN(PART, (unsigned long)uio_resid(uio)), done = 0;

		error = uiomove(part, (int)length, uio);
		if (error != 0) {
			break;
		}
		lck_mtx_lock(&link->lock);
		while (done < length && error == 0) {
			unsigned long room = 0;
			void *to;

			if (link->number == 0) {
				error = ENOTCONN;
				break;
			}
			if (state_of(link) & HOSTED_LINK_BROKEN) {
				error = EPIPE;
				break;
			}
			to = hosted_table->link_space(link->number, &room);
			room = MIN(room, length - done);
			if (room != 0) {
				memcpy(to, part + done, room);
				hosted_table->link_sent(link->number, room);
				done += room;
				some = true;
			} else if (flags & IO_NDELAY) {
				error = EWOULDBLOCK;
			} else {
				error = wait_for_news(link);
			}
		}
		lck_mtx_unlock(&link->lock);
		if (done < length) {
			/* What did not go is the caller's again, who is told how much did. */
			uio_setoffset(uio, uio_offset(uio) - (off_t)(length - done));
			uio_setresid(uio, uio_resid(uio) + (user_ssize_t)(length - done));
		}
	}
	kfree_data(part, PART);
	return some && (error == EWOULDBLOCK || error == EINTR || error == ERESTART) ? 0 : error;
}

static int
link_select(dev_t dev, int which, void *waits, struct proc *process)
{
	struct hostlink *link = link_of(dev);
	unsigned long wanted = which == FREAD ? HOSTED_LINK_BYTES | HOSTED_LINK_ENDED :
	    which == FWRITE ? HOSTED_LINK_SPACE | HOSTED_LINK_BROKEN : 0;
	int ready = 0;

	if (wanted == 0) {
		return 0;
	}
	lck_mtx_lock(&link->lock);
	if (link->number == 0 || (state_of(link) & wanted) != 0) {
		ready = 1;
	} else {
		selrecord(process, which == FREAD ? &link->reads : &link->writes, waits);
	}
	lck_mtx_unlock(&link->lock);
	return ready;
}

/* In a thread, after the host's interrupt. */
static void
news(__unused thread_call_param_t one, __unused thread_call_param_t two)
{
	unsigned long numbers[16];
	const unsigned long most = sizeof(numbers) / sizeof(numbers[0]);
	unsigned long count;

	do {
		count = hosted_table->link_news(numbers, most);
		for (unsigned long i = 0; i < MIN(count, most); i++) {
			for (int place = 0; place < LINKS; place++) {
				struct hostlink *link = links[place];

				if (link == NULL) {
					break;
				}
				lck_mtx_lock(&link->lock);
				if (link->number == numbers[i]) {
					wakeup(link);
					selwakeup(&link->reads);
					selwakeup(&link->writes);
				}
				lck_mtx_unlock(&link->lock);
			}
		}
	} while (count == most);
}

void
hosted_links_came(void)
{
	if (news_call != NULL) {
		(void)thread_call_enter(news_call);
	}
}

static const struct cdevsw link_switch = {
	.d_open = link_open,
	.d_close = link_close,
	.d_read = link_read,
	.d_write = link_write,
	.d_ioctl = link_ioctl,
	.d_stop = eno_stop,
	.d_reset = eno_reset,
	.d_select = link_select,
	.d_mmap = eno_mmap,
	.d_strategy = eno_strat,
	.d_reserved_1 = eno_getc,
	.d_reserved_2 = eno_putc,
};

void
hosted_links_start(void)
{
	news_call = thread_call_allocate_with_options(news, NULL, THREAD_CALL_PRIORITY_KERNEL,
	    THREAD_CALL_OPTIONS_ONCE);
	links_major = cdevsw_add(-1, &link_switch);
	/* Root's alone: whoever has it speaks with the host's programs for the whole guest. */
	if (links_major < 0 || devfs_make_node_clone(makedev(links_major, 0), DEVFS_CHAR, UID_ROOT, GID_WHEEL,
	    0600, link_clone, "hostlink") == NULL) {
		printf("dsx: there is no way to the host's programs\n");
	}
}
