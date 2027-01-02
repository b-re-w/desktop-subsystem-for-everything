// SPDX-License-Identifier: Apache-2.0
// Ending the guest: halt, reboot, and shutdown with the words that a Mac's takes for now. Apple's tell
// parts of macOS that are not published. In DSG every shell ends then, and the next one starts the guest anew.
#include <err.h>
#include <signal.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/reboot.h>
#include <unistd.h>

int main(int argc, char *argv[])
{
	const char *name = strrchr(argv[0], '/') != NULL ? strrchr(argv[0], '/') + 1 : argv[0];
	const bool shuts = strcmp(name, "shutdown") == 0;
	int how = strcmp(name, "halt") == 0 || shuts ? RB_HALT : RB_AUTOBOOT, option;
	bool said = !shuts;

	while ((option = getopt(argc, argv, shuts ? "hprk" : "lnq")) != -1) {
		switch (option) {
		case 'h':
		case 'p':
			how = RB_HALT;
			said = true;
			break;
		case 'r':
			how = RB_AUTOBOOT;
			said = true;
			break;
		case 'l':
		case 'n':
		case 'q':
			break;
		default:
			said = false;
			optind = argc;
			break;
		}
	}
	if (!said || (shuts && (optind >= argc || strcmp(argv[optind], "now") != 0)) || (!shuts && optind < argc)) {
		fprintf(stderr, shuts ? "usage: shutdown -h | -r now\n" : "usage: %s\n", name);
		return 1;
	}
	if (geteuid() != 0) {
		errx(1, "only root ends the system");
	}
	// Whoever started this may be gone before it is through.
	signal(SIGHUP, SIG_IGN);
	signal(SIGTERM, SIG_IGN);
	kill(-1, SIGTERM);
	sync();
	reboot(how);
	err(1, "the kernel does not end");
}
