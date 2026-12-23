/* SPDX-License-Identifier: (GPL-2.0-only WITH Linux-syscall-note) OR Apache-2.0 */
/*
 * Connections to programs of the host, for a program of the guest.
 *
 * Each such program has a device, /dev/host-<name>, so who may reach it is decided as for any
 * file. A program opens the device and asks it for a connection. What it gets is the file of a
 * connected stream socket, closed on exec, that does what a stream socket does: send, recv,
 * poll, shutdown and the time limits of SOL_SOCKET.
 *
 * The device itself can be polled: POLLIN while the host takes its program as listening. Once
 * the program went away after the device was opened (a connection it ended or did not take, or
 * it started again), that file says POLLHUP from then on, as a terminal that was hung up does.
 * Who waits for the program to come back opens the device again and waits for POLLIN, which
 * comes when the program says it listens again: nobody needs to try on a timer.
 *
 * Where the program of the host runs inside the kernel's own process, the connection also has
 * memory that both sides map, for what is too large to send: the program of the guest maps the
 * socket once, from offset 0, shared, for reading and writing, as long as it wants it to be, up
 * to HOSTED_LINK_SHARED_MOST bytes. It reads as zeros at first. What goes there and how the two
 * sides tell each other about it is theirs to agree on. ENODEV: the program of the host is
 * elsewhere and maps nothing; EBUSY: the socket has its memory already. The memory stays as
 * long as the mapping does, also after the socket is closed, and the program of the host lets
 * go of it once the connection has ended.
 *
 * A program of the host that runs elsewhere can have memory of the guest's program instead: the
 * program of the guest asks the socket to lend it a range of its own addresses
 * (HOSTED_LINK_LEND), and the program of the host maps those very pages, at the same addresses
 * when it has nothing there. The guest's program uses them as before. The pages stay where they
 * are until the program of the host lets go of them or ends, also when the socket is closed or
 * the guest's program unmaps them or ends; the two sides agree over the connection on when that
 * is. The key is two words of chance that the guest's program told the program of the host over
 * the connection before: the memory goes to the program that heard them and to nobody else.
 * EOPNOTSUPP: the program of the host cannot have memory. When it can but is not reached with
 * it, the connection ends.
 */
#ifndef _UAPI_ASM_HOSTED_LINK_H
#define _UAPI_ASM_HOSTED_LINK_H

#include <linux/ioctl.h>
#include <linux/types.h>

/* Returns the file. ECONNREFUSED: the host's program does not answer now. */
#define HOSTED_LINK_CONNECT	_IO('H', 0xd0)

/* What a program of the guest lends: whole pages of its own. */
struct hosted_link_loan {
	__u64 address;
	__u64 length;
	__u64 key[2];
	__u64 flags;	/* HOSTED_LINK_LEND_READ or 0 */
};

/* The guest's program cannot write the memory itself, and the program of the host must not. */
#define HOSTED_LINK_LEND_READ	1

/* On the connected socket. Returns 0 once the memory is on its way to the program. */
#define HOSTED_LINK_LEND	_IOW('H', 0xd1, struct hosted_link_loan)

/* The most memory a connection shares with the host. */
#define HOSTED_LINK_SHARED_MOST	(256UL << 20)

#endif
