/* SPDX-License-Identifier: Apache-2.0 */
#pragma once
/*
 * The mark a downloaded file carries. Its kernel part is not published, so no file has one. These
 * are the answers copyfile.c itself gives on a system without the mark.
 */
#include <stddef.h>
#include <stdint.h>

typedef void *qtn_file_t;

#define QTN_SERIALIZED_DATA_MAX 0
#define QTN_FLAG_DO_NOT_TRANSLOCATE 0

static const char qtn_xattr_name[] __attribute__((unused)) = "com.apple.quarantine";

static inline qtn_file_t qtn_file_alloc(void) { return NULL; }
static inline int qtn_file_init_with_fd(qtn_file_t file, int fd) { return -1; }
static inline int qtn_file_init_with_path(qtn_file_t file, const char *path) { return -1; }
static inline int qtn_file_init_with_data(qtn_file_t file, const void *data, size_t size)
{
	return -1;
}
static inline void qtn_file_free(qtn_file_t file) {}
static inline int qtn_file_apply_to_path(qtn_file_t file, const char *path) { return 0; }
static inline int qtn_file_apply_to_fd(qtn_file_t file, int fd) { return 0; }
static inline char *qtn_error(int error) { return NULL; }
static inline int qtn_file_to_data(qtn_file_t file, char *data, size_t *size) { return -1; }
static inline qtn_file_t qtn_file_clone(qtn_file_t file) { return NULL; }
static inline uint32_t qtn_file_get_flags(qtn_file_t file) { return 0; }
static inline int qtn_file_set_flags(qtn_file_t file, uint32_t flags) { return 0; }
