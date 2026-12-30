#ifndef TAG_FILE_MANAGER_FILEINFO_H
#define TAG_FILE_MANAGER_FILEINFO_H

#ifdef __cplusplus
extern "C" {
#endif

/// Returns 1 when the path is a cloud-only / not-downloaded placeholder.
/// Uses metadata only; does not read file contents.
int tfm_is_cloud_only(const char *path);

#ifdef __cplusplus
}
#endif

#endif
