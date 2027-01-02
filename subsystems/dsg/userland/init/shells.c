// SPDX-License-Identifier: Apache-2.0
// The shells of the host's terminals. It connects to DSG's service on the host and says Hello. For each
// shell that the service asks for, a process of its own connects again, starts the program with a
// terminal or on pipes, and carries its bytes, its size and its end (guest.proto, host_api.proto). So a
// terminal that takes nothing more holds up its own shell alone.
//
// It ends when the service says so or is gone. Who started it then halts the kernel.
#include <errno.h>
#include <fcntl.h>
#include <grp.h>
#include <paths.h>
#include <signal.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/select.h>
#include <sys/wait.h>
#include <termios.h>
#include <unistd.h>
#include <util.h>

#include "person.h"
#include "protocol.h"

extern char **environ;

// The device of dsx/kernel/xnu/osfmk/hosted/hosted_link.c.
struct hostlink_name {
	char name[64];
};
#define HOSTLINK _PATH_DEV "hostlink"
#define HOSTLINK_CONNECT _IOW('L', 1, struct hostlink_name)
#define SERVICE "dsg"

// SHELL_INPUT_WINDOW of dsx/protocol: so many bytes may come that were not said to be taken.
#define WINDOW (64u << 10)
// What a shell writes goes in parts of at most this.
#define PART (16u << 10)
// No message that comes is longer: a window of input and what is around it.
#define FRAME_MOST (WINDOW + 64)
// What a terminal takes as the end of its input.
#define END_OF_INPUT 4
// How a shell reports a command that it could not run.
#define NOT_STARTED 127

static void say(const char *format, ...)
{
	char text[256] = "dsg-shells: ";
	const size_t own = strlen(text);
	va_list arguments;

	va_start(arguments, format);
	vsnprintf(text + own, sizeof(text) - own - 1, format, arguments);
	va_end(arguments);
	strlcat(text, "\n", sizeof(text));
	(void)write(STDERR_FILENO, text, strlen(text));
}

static struct span text_of(const char *text)
{
	return (struct span){ (const uint8_t *)text, strlen(text) };
}

static char *string_of(struct span span)
{
	char *text = malloc(span.length + 1);

	if (text != NULL) {
		if (span.length != 0) {
			memcpy(text, span.data, span.length);
		}
		text[span.length] = '\0';
	}
	return text;
}

// The connection to the service

static int reach_service(void)
{
	struct hostlink_name name = { SERVICE };
	const int link = open(HOSTLINK, O_RDWR | O_CLOEXEC);

	if (link >= 0 && ioctl(link, HOSTLINK_CONNECT, &name) != 0) {
		const int error = errno;

		close(link);
		errno = error;
		return -1;
	}
	return link;
}

static bool write_all(int to, const uint8_t *bytes, size_t length)
{
	while (length != 0) {
		const ssize_t written = write(to, bytes, length);

		if (written < 0 && errno == EINTR) {
			continue;
		}
		if (written <= 0) {
			return false;
		}
		bytes += written;
		length -= (size_t)written;
	}
	return true;
}

// Sends `message` as the part `part` of an envelope, in one frame.
static bool send_part(int link, uint32_t part, const uint8_t *message, size_t size)
{
	uint8_t *frame = malloc(4 + 20 + size);
	size_t length;
	bool sent;

	if (frame == NULL) {
		return false;
	}
	length = put_bytes(frame + 4, part, (struct span){ message, size });
	for (int i = 0; i < 4; i++) {
		frame[i] = (uint8_t)(length >> 8 * i);
	}
	sent = write_all(link, frame, 4 + length);
	free(frame);
	return sent;
}

// What came and is no whole frame yet.
struct coming {
	uint8_t bytes[4 + FRAME_MOST];
	size_t length;
};

// Reads what is there. False when the other side is gone.
static bool read_more(int link, struct coming *coming)
{
	const ssize_t got = read(link, coming->bytes + coming->length, sizeof(coming->bytes) - coming->length);

	if (got < 0 && errno == EINTR) {
		return true;
	}
	if (got <= 0) {
		return false;
	}
	coming->length += (size_t)got;
	return true;
}

// The next whole frame: 1 and where it is, 0 when there is none yet, and -1 when it cannot be one.
static int next_frame(struct coming *coming, size_t *used, struct span *frame)
{
	const uint8_t *at = coming->bytes + *used;
	const size_t left = coming->length - *used;
	size_t length = 0;

	if (left < 4) {
		return 0;
	}
	for (int i = 0; i < 4; i++) {
		length |= (size_t)at[i] << 8 * i;
	}
	if (length > FRAME_MOST) {
		return -1;
	}
	if (left - 4 < length) {
		return 0;
	}
	*frame = (struct span){ at + 4, length };
	*used += 4 + length;
	return 1;
}

static void forget_used(struct coming *coming, size_t used)
{
	memmove(coming->bytes, coming->bytes + used, coming->length - used);
	coming->length -= used;
}

// One shell

static struct session {
	int link;
	pid_t process;          // 0 once it ended
	int status;
	bool pty;
	int input;              // -1 once it is closed
	int outputs[2];         // the second is for errors, and -1 with a terminal
	uint8_t waits[WINDOW];  // what the shell has not taken of its input
	size_t waiting;
	size_t untold;          // how many it took that the host was not told of
	bool ends;              // no input comes behind what waits
} session;

// Written to as a child ends, so that select() returns.
static int child_ends[2];

static void child_ended(int signal)
{
	const int error = errno;

	(void)signal;
	(void)write(child_ends[1], "", 1);
	errno = error;
}

static bool send_exit(int link, int code, const char *why)
{
	struct shell_exited exited = { .exit_code = code, .error = text_of(why) };
	uint8_t *message = malloc(64 + exited.error.length);
	const bool sent = message != NULL &&
		send_part(link, HOST_API_SHELL_EXITED, message, put_shell_exited(message, &exited));

	free(message);
	return sent;
}

// In the shell's own process: what it runs, which does not return.
static void become(const struct open_shell *asked) __attribute__((noreturn));
static void become(const struct open_shell *asked)
{
	// Until there is a user everything is root's.
	static struct passwd person;
	const struct passwd *user = first_person(&person) ? &person : getpwuid(getuid());
	const char *home = user != NULL ? user->pw_dir : "/";
	const char *shell = user != NULL && user->pw_shell[0] != '\0' ? user->pw_shell : _PATH_BSHELL;
	char *terminal = string_of(asked->terminal);
	char *words[LIST_MOST + 1] = { NULL };
	static char *none[] = { NULL };
	char own[256];

	for (int i = 1; i < NSIG; i++) {
		signal(i, SIG_DFL);
	}
	if (user != NULL && user->pw_uid != 0) {
		// A terminal is its user's, as one that somebody signed in at.
		if (isatty(STDIN_FILENO)) {
			(void)fchown(STDIN_FILENO, user->pw_uid, (gid_t)-1);
		}
		(void)setlogin(user->pw_name);
		if (initgroups(user->pw_name, user->pw_gid) != 0 || setgid(user->pw_gid) != 0 ||
			setuid(user->pw_uid) != 0) {
			fprintf(stderr, "dsg: the rights of %s: %s\n", user->pw_name, strerror(errno));
			_exit(NOT_STARTED);
		}
	}
	environ = none;
	setenv("PATH", _PATH_STDPATH, 1);
	setenv("HOME", home, 1);
	setenv("SHELL", shell, 1);
	setenv("USER", user != NULL ? user->pw_name : "root", 1);
	setenv("LOGNAME", user != NULL ? user->pw_name : "root", 1);
	setenv("LANG", "C.UTF-8", 1);
	if (terminal != NULL && terminal[0] != '\0') {
		setenv("TERM", terminal, 1);
	}
	if (chdir(home) != 0) {
		(void)chdir("/");
	}
	if (asked->command_count == 0) {
		const char *name = strrchr(shell, '/');

		// A dash in front of its name makes it a login shell.
		snprintf(own, sizeof(own), "-%s", name != NULL ? name + 1 : shell);
		words[0] = own;
		execv(shell, words);
		fprintf(stderr, "%s: %s\n", shell, strerror(errno));
	} else {
		for (size_t i = 0; i < asked->command_count; i++) {
			words[i] = string_of(asked->command[i]);
		}
		execvp(words[0], words);
		fprintf(stderr, "%s: %s\n", words[0], strerror(errno));
	}
	_exit(NOT_STARTED);
}

static void keep_open(int file, bool waits)
{
	fcntl(file, F_SETFD, FD_CLOEXEC);
	if (!waits) {
		fcntl(file, F_SETFL, fcntl(file, F_GETFL) | O_NONBLOCK);
	}
}

// Starts what was asked for. NULL, or what could not be done.
static const char *start(const struct open_shell *asked)
{
	struct winsize size = { .ws_row = (unsigned short)asked->rows, .ws_col = (unsigned short)asked->cols };
	int input[2], output[2], errors[2];

	session.pty = asked->pty;
	if (asked->pty) {
		int ours;

		session.process = forkpty(&ours, NULL, NULL, &size);
		if (session.process < 0) {
			return "a terminal";
		}
		if (session.process == 0) {
			become(asked);
		}
		keep_open(ours, false);
		session.input = session.outputs[0] = ours;
		session.outputs[1] = -1;
		return NULL;
	}
	if (pipe(input) != 0 || pipe(output) != 0 || pipe(errors) != 0) {
		return "a pipe";
	}
	session.process = fork();
	if (session.process < 0) {
		return "a process";
	}
	if (session.process == 0) {
		setsid();
		dup2(input[0], STDIN_FILENO);
		dup2(output[1], STDOUT_FILENO);
		dup2(errors[1], STDERR_FILENO);
		for (int i = 0; i < 2; i++) {
			close(input[i]);
			close(output[i]);
			close(errors[i]);
		}
		become(asked);
	}
	close(input[0]);
	close(output[1]);
	close(errors[1]);
	session.input = input[1];
	session.outputs[0] = output[0];
	session.outputs[1] = errors[0];
	keep_open(session.input, false);
	keep_open(session.outputs[0], false);
	keep_open(session.outputs[1], false);
	return NULL;
}

static void close_input(void)
{
	// With a terminal this is its output too.
	if (!session.pty && session.input >= 0) {
		close(session.input);
	}
	session.input = -1;
}

// Counts bytes as taken, and tells the host once they are half of the window.
static bool took(size_t count)
{
	struct shell_input_taken taken;
	uint8_t message[32];

	session.untold += count;
	if (session.untold < WINDOW / 2) {
		return true;
	}
	taken.count = (uint32_t)session.untold;
	session.untold = 0;
	return send_part(session.link, HOST_API_SHELL_INPUT_TAKEN, message, put_shell_input_taken(message, &taken));
}

// Gives the shell what waits for it, as far as it takes it. False when the host is gone.
static bool feed(void)
{
	while (session.waiting != 0) {
		ssize_t written = (ssize_t)session.waiting;

		if (session.input >= 0) {
			written = write(session.input, session.waits, session.waiting);
			if (written < 0 && (errno == EINTR || errno == EAGAIN)) {
				return true;
			}
			if (written <= 0) {
				// The shell closed it, and what still comes goes nowhere.
				close_input();
				continue;
			}
		}
		session.waiting -= (size_t)written;
		memmove(session.waits, session.waits + written, session.waiting);
		if (!took((size_t)written)) {
			return false;
		}
	}
	if (session.ends && session.input >= 0) {
		const uint8_t end = END_OF_INPUT;

		if (session.pty && write(session.input, &end, 1) < 0 && errno == EAGAIN) {
			return true;
		}
		session.ends = false;
		close_input();
	}
	return true;
}

// Passes on what the shell wrote to the output `which`. 1 when there was some, 0 when there is none now
// or ever again, and -1 when the host is gone.
static int pass_output(int which)
{
	static uint8_t bytes[PART], message[PART + 64];
	const ssize_t got = read(session.outputs[which], bytes, sizeof(bytes));
	struct shell_output output;

	if (got < 0 && (errno == EAGAIN || errno == EINTR)) {
		return 0;
	}
	if (got <= 0) {
		if (!session.pty) {
			close(session.outputs[which]);
		}
		session.outputs[which] = -1;
		return 0;
	}
	output = (struct shell_output){ .data = { bytes, (size_t)got }, .stderr_ = which == 1 };
	return send_part(session.link, HOST_API_SHELL_OUTPUT, message, put_shell_output(message, &output)) ? 1 : -1;
}

// What the host sent for the shell. False when it cannot be understood.
static bool hear(struct span frame)
{
	struct shell_input input;
	struct shell_resize resize;
	struct span part;
	uint32_t which;

	if (!envelope_part(frame.data, frame.length, &which, &part)) {
		return false;
	}
	switch (which) {
	case HOST_API_SHELL_INPUT:
		if (!get_shell_input(part.data, part.length, &input) ||
			input.data.length > sizeof(session.waits) - session.waiting) {
			return false;
		}
		if (input.data.length != 0) {
			memcpy(session.waits + session.waiting, input.data.data, input.data.length);
			session.waiting += input.data.length;
		}
		return true;
	case HOST_API_SHELL_RESIZE:
		if (!get_shell_resize(part.data, part.length, &resize)) {
			return false;
		}
		if (session.pty && session.outputs[0] >= 0) {
			struct winsize size = {
				.ws_row = (unsigned short)resize.rows, .ws_col = (unsigned short)resize.cols,
			};

			ioctl(session.outputs[0], TIOCSWINSZ, &size);
		}
		return true;
	case HOST_API_SHELL_INPUT_END:
		session.ends = true;
		return true;
	default:
		// Of a newer host, or nothing for a shell.
		return true;
	}
}

static void forget_children(void)
{
	char bytes[64];
	int status;
	pid_t ended;

	while (read(child_ends[0], bytes, sizeof(bytes)) > 0) {
	}
	while ((ended = waitpid(-1, &status, WNOHANG)) > 0) {
		if (ended == session.process) {
			session.process = 0;
			session.status = status;
		}
	}
}

// Carries the shell until it ends or the host is gone. Whether the host is still there.
static bool carry(void)
{
	static struct coming coming;

	while (session.process != 0) {
		fd_set reads, writes;
		size_t used = 0;
		struct span frame;
		int most = session.link > child_ends[0] ? session.link : child_ends[0], told;

		FD_ZERO(&reads);
		FD_ZERO(&writes);
		FD_SET(session.link, &reads);
		FD_SET(child_ends[0], &reads);
		for (int i = 0; i < 2; i++) {
			if (session.outputs[i] >= 0) {
				FD_SET(session.outputs[i], &reads);
				most = session.outputs[i] > most ? session.outputs[i] : most;
			}
		}
		if (session.input >= 0 && (session.waiting != 0 || session.ends)) {
			FD_SET(session.input, &writes);
			most = session.input > most ? session.input : most;
		}
		if (select(most + 1, &reads, &writes, NULL, NULL) < 0) {
			if (errno == EINTR) {
				continue;
			}
			return true;
		}
		for (int i = 0; i < 2; i++) {
			if (session.outputs[i] >= 0 && FD_ISSET(session.outputs[i], &reads) && pass_output(i) < 0) {
				return false;
			}
		}
		if (FD_ISSET(session.link, &reads)) {
			if (!read_more(session.link, &coming)) {
				return false;
			}
			while ((told = next_frame(&coming, &used, &frame)) > 0) {
				if (!hear(frame)) {
					return false;
				}
			}
			if (told < 0) {
				return false;
			}
			forget_used(&coming, used);
		}
		if (!feed()) {
			return false;
		}
		if (FD_ISSET(child_ends[0], &reads)) {
			forget_children();
		}
	}
	// What it wrote before it ended. Whoever it left behind may go on writing, and is not waited for.
	for (int i = 0; i < 2; i++) {
		while (session.outputs[i] >= 0) {
			const int passed = pass_output(i);

			if (passed < 0) {
				return false;
			}
			if (passed == 0) {
				break;
			}
		}
	}
	return true;
}

// The process that one shell has to itself.
static void serve(const struct open_shell *asked) __attribute__((noreturn));
static void serve(const struct open_shell *asked)
{
	struct shell_opened opened = { .shell = asked->shell };
	struct sigaction action = { .sa_handler = child_ended, .sa_flags = SA_RESTART };
	uint8_t message[32];
	const char *failed;
	int code;

	session.link = reach_service();
	if (session.link < 0 ||
		!send_part(session.link, GUEST_SHELL_OPENED, message, put_shell_opened(message, &opened))) {
		say("shell %llu has no connection: %s", asked->shell, strerror(errno));
		_exit(1);
	}
	if (pipe(child_ends) != 0) {
		send_exit(session.link, NOT_STARTED, "the guest has no room for a shell");
		_exit(1);
	}
	keep_open(child_ends[0], false);
	keep_open(child_ends[1], false);
	sigaction(SIGCHLD, &action, NULL);
	failed = start(asked);
	if (failed != NULL) {
		char why[128];

		snprintf(why, sizeof(why), "the guest cannot make %s: %s", failed, strerror(errno));
		send_exit(session.link, NOT_STARTED, why);
		_exit(1);
	}
	if (!carry()) {
		// The terminal is gone, so what runs in it is hung up.
		if (session.process != 0) {
			kill(-session.process, SIGHUP);
			kill(session.process, SIGHUP);
			kill(-session.process, SIGCONT);
		}
		_exit(0);
	}
	code = WIFSIGNALED(session.status) ? 128 + WTERMSIG(session.status) : WEXITSTATUS(session.status);
	send_exit(session.link, code, "");
	_exit(0);
}

static void not_opened(int link, uint64_t shell, const char *why)
{
	struct shell_not_opened message = { .shell = shell, .failure = text_of(why) };
	uint8_t bytes[256];

	send_part(link, GUEST_SHELL_NOT_OPENED, bytes, put_shell_not_opened(bytes, &message));
}

int main(void)
{
	static const uint8_t hash[] = GUEST_SCHEMA_HASH;
	static struct coming coming;
	struct hello hello = { .schema_hash = { hash, sizeof(hash) } };
	struct open_shell asked;
	struct span frame, part;
	uint8_t message[64];
	uint32_t which;
	int told = 0, link = reach_service();

	if (link < 0 || !send_part(link, GUEST_HELLO, message, put_hello(message, &hello))) {
		say("the host's service does not answer: %s", strerror(errno));
		return 1;
	}
	signal(SIGPIPE, SIG_IGN);
	// Nobody asks how the process of a shell ended.
	signal(SIGCHLD, SIG_IGN);
	while (told >= 0 && read_more(link, &coming)) {
		size_t used = 0;

		while ((told = next_frame(&coming, &used, &frame)) > 0) {
			if (!envelope_part(frame.data, frame.length, &which, &part)) {
				told = -1;
				break;
			}
			if (which == GUEST_POWER_OFF) {
				return 0;
			}
			if (which != GUEST_OPEN_SHELL) {
				continue;
			}
			if (!get_open_shell(part.data, part.length, &asked)) {
				told = -1;
				break;
			}
			switch (fork()) {
			case 0:
				close(link);
				signal(SIGCHLD, SIG_DFL);
				serve(&asked);
			case -1:
				not_opened(link, asked.shell, strerror(errno));
				break;
			default:
				break;
			}
		}
		forget_used(&coming, used);
	}
	if (told < 0) {
		say("the host said something that is no message");
		return 1;
	}
	// The service is gone, and with it everybody who could open a shell.
	return 0;
}
