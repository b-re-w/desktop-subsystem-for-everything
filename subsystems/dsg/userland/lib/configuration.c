// SPDX-License-Identifier: Apache-2.0
// What libSystem calls of the network configuration's library around fork(2). It keeps nothing.
void _libSC_info_fork_prepare(void) {}
void _libSC_info_fork_parent(void) {}
void _libSC_info_fork_child(void) {}
