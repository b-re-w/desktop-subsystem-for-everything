// SPDX-License-Identifier: Apache-2.0
// The smallest program that goes through everything below main(): the kernel maps it and dyld, dyld
// maps libSystem and its members, libSystem starts them, and main() writes one line.
#include <string.h>
#include <unistd.h>

int main(int argc, char *argv[])
{
	static const char line[] = "hello from dyld and libSystem\n";
	return write(STDOUT_FILENO, line, strlen(line)) == (ssize_t)strlen(line) ? 0 : 1;
}
