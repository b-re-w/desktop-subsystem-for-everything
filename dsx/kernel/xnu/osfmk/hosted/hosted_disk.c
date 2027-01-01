/* SPDX-License-Identifier: Apache-2.0 */
/*
 * Disks that are files of the host. Each is a file in a folder that the host shares, named on the
 * kernel's command line as for every guest's kernel:
 *
 *   hosted_disk=<name>=<folder>/<path of the file in it>            to be read only
 *   hosted_disk_writable=<name>=<folder>/<path of the file in it>
 *
 * and is the devices /dev/<name> and /dev/r<name>. rd=<name> is the root. What is written has reached the
 * host's disk when a flush returns, and what the file system has no use for any more is given back to the
 * host (DKIOCUNMAP). A file with holes takes the host's room only for what was written.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/buf.h>
#include <sys/conf.h>
#include <sys/disk.h>
#include <sys/errno.h>
#include <sys/fcntl.h>
#include <sys/proc_internal.h>
#include <sys/stat.h>
#include <sys/uio.h>
#include <sys/vnode.h>
#include <miscfs/devfs/devfs.h>
#include <kern/kalloc.h>
#include <libkern/libkern.h>
#include <os/overflow.h>
#include <pexpert/pexpert.h>
#include <stdbool.h>
#include <string.h>

#include "host_table.h"
#include "hosted.h"

/* What the host says of a file, in the order it writes it (asm/host.h). */
struct hosted_about {
	unsigned long id;
	long born, read, changed;
	unsigned long size;
	unsigned int kind, links, read_only, folds, mode, rest;
};

/* What a file is opened to do (HOSTED_READ and HOSTED_WRITE there). */
#define OPEN_READ       1ul
#define OPEN_WRITE      2ul

#define DISKS           4
#define SECTOR          512u
/* The most that one call of a program reads or writes at a time. */
#define PART            (64u * 1024)

static struct disk {
	char name[16];
	unsigned long open;     /* the host's number, 0 for a place that has no disk */
	uint64_t size;
	bool writable;
	uint32_t block;         /* what a block number counts, which a file system sets */
} disks[DISKS];

static int block_major, character_major;

static struct disk *
disk_of(dev_t dev)
{
	return minor(dev) < DISKS && disks[minor(dev)].open != 0 ? &disks[minor(dev)] : NULL;
}

/* Reads or writes all of it. What a file lacks at its end is zeros. */
static int
transfer(const struct disk *disk, bool write, uint64_t at, char *bytes, unsigned long length)
{
	while (length != 0) {
		const long done = write ? hosted_table->file_write(disk->open, at, bytes, length) :
		    hosted_table->file_read(disk->open, at, bytes, length);

		if (done < 0 || (write && done == 0)) {
			/* The host's numbers for errors are Linux's, and only this one is told apart. */
			return write && (done == -28 || done == 0) ? ENOSPC : EIO;
		}
		if (done == 0) {
			bzero(bytes, length);
			return 0;
		}
		at += (unsigned long)done;
		bytes += done;
		length -= (unsigned long)done;
	}
	return 0;
}

static int
disk_open(dev_t dev, int flags, __unused int type, __unused struct proc *process)
{
	const struct disk *disk = disk_of(dev);

	if (disk == NULL) {
		return ENXIO;
	}
	return (flags & FWRITE) && !disk->writable ? EROFS : 0;
}

static int
disk_close(__unused dev_t dev, __unused int flags, __unused int type, __unused struct proc *process)
{
	return 0;
}

static void
disk_strategy(struct buf *bp)
{
	const struct disk *disk = disk_of(buf_device(bp));
	const bool write = !(buf_flags(bp) & B_READ);
	const uint32_t length = buf_count(bp);
	uint32_t resting = length;
	uint64_t at;
	caddr_t bytes;
	int error = 0;

	if (disk == NULL) {
		error = ENXIO;
	} else if (write && !disk->writable) {
		error = EROFS;
	} else {
		at = (uint64_t)buf_blkno(bp) * disk->block;
		if (at >= disk->size) {
			/* At the end there is nothing, and behind it nothing may be asked for. */
			error = at == disk->size ? 0 : EINVAL;
		} else if ((error = buf_map(bp, &bytes)) == 0) {
			const uint32_t part = (uint32_t)MIN((uint64_t)length, disk->size - at);

			error = transfer(disk, write, at, bytes, part);
			if (error == 0) {
				resting = length - part;
			}
			(void)buf_unmap(bp);
		}
	}
	if (error != 0) {
		buf_seterror(bp, error);
	}
	buf_setresid(bp, resting);
	buf_biodone(bp);
}

/* A program's read or write of the character device, at any place. */
static int
disk_rw(dev_t dev, struct uio *uio, __unused int flags)
{
	const struct disk *disk = disk_of(dev);
	const bool write = uio_rw(uio) == UIO_WRITE;
	char *bytes;
	int error = 0;

	if (disk == NULL) {
		return ENXIO;
	}
	if (uio_offset(uio) < 0) {
		return EINVAL;
	}
	if (write && !disk->writable) {
		return EROFS;
	}
	bytes = kalloc_data(PART, Z_WAITOK);
	while (error == 0 && uio_resid(uio) > 0 && (uint64_t)uio_offset(uio) < disk->size) {
		const uint64_t at = (uint64_t)uio_offset(uio);
		const unsigned long length = MIN(MIN((uint64_t)uio_resid(uio), disk->size - at), PART);

		if (write) {
			error = uiomove(bytes, (int)length, uio);
		}
		if (error == 0) {
			error = transfer(disk, write, at, bytes, length);
		}
		if (error == 0 && !write) {
			error = uiomove(bytes, (int)length, uio);
		}
	}
	kfree_data(bytes, PART);
	return error;
}

static int
give_back(const struct disk *disk, const dk_unmap_t *wanted)
{
	for (uint32_t i = 0; i < wanted->extentsCount; i++) {
		const dk_extent_t *extent = &wanted->extents[i];
		uint64_t end;

		if (os_add_overflow(extent->offset, extent->length, &end) || end > disk->size) {
			return EINVAL;
		}
		/* A host that kept it lost nothing. */
		(void)hosted_table->file_clear(disk->open, extent->offset, extent->length);
	}
	return 0;
}

static int
disk_ioctl(dev_t dev, u_long command, caddr_t data, __unused int flags, struct proc *process)
{
	struct disk *disk = disk_of(dev);
	uint32_t *number = (uint32_t *)(void *)data;
	uint64_t *wide = (uint64_t *)(void *)data;

	if (disk == NULL) {
		return ENXIO;
	}
	switch (command) {
	case DKIOCGETBLOCKSIZE:
		*number = disk->block;
		return 0;
	case DKIOCSETBLOCKSIZE:
		if (*number < SECTOR || *number > PAGE_SIZE || (*number & (*number - 1)) != 0) {
			return EINVAL;
		}
		disk->block = *number;
		return 0;
	case DKIOCGETPHYSICALBLOCKSIZE:
		*number = PAGE_SIZE;
		return 0;
	case DKIOCGETBLOCKCOUNT:
		*wide = disk->size / disk->block;
		return 0;
	case DKIOCISWRITABLE:
		*number = disk->writable;
		return 0;
	case DKIOCISSOLIDSTATE:
		*number = 1;
		return 0;
	case DKIOCGETFEATURES:
		*number = disk->writable ? DK_FEATURE_UNMAP : 0;
		return 0;
	case DKIOCSYNCHRONIZE:
	case DKIOCSYNCHRONIZECACHE:
		return disk->writable && hosted_table->file_sync(disk->open) < 0 ? EIO : 0;
	case DKIOCUNMAP:
		/* The list is in the kernel's memory when a file system of its own asks, and in a program's else. */
		if (process != kernproc) {
			return ENOTSUP;
		}
		return disk->writable ? give_back(disk, (const dk_unmap_t *)(void *)data) : EROFS;
	default:
		return ENOTTY;
	}
}

static int
disk_size(dev_t dev)
{
	const struct disk *disk = disk_of(dev);

	return disk == NULL ? -1 : (int)disk->block;
}

static const struct bdevsw block_switch = {
	.d_open = disk_open,
	.d_close = disk_close,
	.d_strategy = disk_strategy,
	.d_ioctl = disk_ioctl,
	.d_dump = eno_dump,
	.d_psize = disk_size,
	.d_type = D_DISK,
};

static const struct cdevsw character_switch = {
	.d_open = disk_open,
	.d_close = disk_close,
	.d_read = disk_rw,
	.d_write = disk_rw,
	.d_ioctl = disk_ioctl,
	.d_stop = eno_stop,
	.d_reset = eno_reset,
	.d_select = eno_select,
	.d_mmap = eno_mmap,
	.d_strategy = eno_strat,
	.d_reserved_1 = eno_getc,
	.d_reserved_2 = eno_putc,
	.d_type = D_DISK,
};

/* Makes the disk that `value` says: <name>=<folder>/<path>. */
static void
add(const char *value, bool writable)
{
	const char *equal = strchr(value, '='), *slash = equal == NULL ? NULL : strchr(equal, '/');
	struct hosted_about about;
	struct disk *disk = NULL;
	unsigned long open;
	long answer;
	int place;

	for (place = 0; place < DISKS; place++) {
		if (disks[place].open == 0) {
			disk = &disks[place];
			break;
		}
	}
	if (disk == NULL || slash == NULL || equal == value || (size_t)(equal - value) >= sizeof(disk->name)) {
		printf("dsx: this is no disk: %s\n", value);
		return;
	}
	answer = hosted_table->folder_find(equal + 1, (unsigned long)(slash - equal - 1));
	if (answer >= 0) {
		answer = hosted_table->file_open((unsigned long)answer, slash, strlen(slash),
		    OPEN_READ | (writable ? OPEN_WRITE : 0), &about, &open);
	}
	if (answer < 0) {
		printf("dsx: the host does not open the disk %s: %ld\n", value, answer);
		return;
	}
	strlcpy(disk->name, value, (size_t)(equal - value) + 1);
	disk->open = open;
	disk->size = about.size & ~(uint64_t)(PAGE_SIZE - 1);
	disk->writable = writable;
	disk->block = SECTOR;
	(void)devfs_make_node(makedev(block_major, place), DEVFS_BLOCK, UID_ROOT, GID_OPERATOR,
	    writable ? 0640 : 0440, "%s", disk->name);
	(void)devfs_make_node(makedev(character_major, place), DEVFS_CHAR, UID_ROOT, GID_OPERATOR,
	    writable ? 0640 : 0440, "r%s", disk->name);
	printf("dsx: %s is %llu MiB, to be %s\n", disk->name, disk->size >> 20, writable ? "written" : "read");
}

/* Every word of the command line that begins with `name`. */
static void
add_each(const char *name, bool writable)
{
	const char *at = PE_boot_args();
	const size_t length = strlen(name);

	while (*at != '\0') {
		const char *end = strchr(at, ' ');
		const size_t word = end == NULL ? strlen(at) : (size_t)(end - at);
		char value[256];

		if (word > length && strncmp(at, name, length) == 0 && word - length < sizeof(value)) {
			memcpy(value, at + length, word - length);
			value[word - length] = '\0';
			add(value, writable);
		}
		at += word;
		while (*at == ' ') {
			at++;
		}
	}
}

void
hosted_disks_start(void)
{
	block_major = bdevsw_add(-1, &block_switch);
	character_major = cdevsw_add_with_bdev(-1, &character_switch, block_major);
	if (block_major < 0 || character_major < 0) {
		printf("dsx: the kernel has no room for disks\n");
		return;
	}
	add_each("hosted_disk=", false);
	add_each("hosted_disk_writable=", true);
}

/* The disk of this name, or NODEV. For the root (iokit/bsddev/IOKitBSDInit.cpp). */
extern dev_t hosted_disk_called(const char *name);

dev_t
hosted_disk_called(const char *name)
{
	for (int place = 0; place < DISKS; place++) {
		if (disks[place].open != 0 && strcmp(disks[place].name, name) == 0) {
			return makedev(block_major, place);
		}
	}
	return NODEV;
}
