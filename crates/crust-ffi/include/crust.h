#ifndef CRUST_FFI_H
#define CRUST_FFI_H

#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>

/**
 * Output format selector for C FFI export functions.
 */
typedef enum CrustFormat {
    Dwg = 0,
    DxfAscii = 1,
    DxfBinary = 2,
} CrustFormat;

/**
 * Opaque CAD document handle managed by `crust_doc_new` / `crust_doc_free`.
 */
typedef struct CrustDocument CrustDocument;

/**
 * Heap-allocated byte buffer returned by serialization APIs; release with [`crust_bytes_free`].
 */
typedef struct CrustBytes {
    uint8_t *data;
    uintptr_t len;
    uintptr_t cap;
} CrustBytes;

#ifdef __cplusplus
extern "C" {
#endif // __cplusplus

/**
 * Returns the thread-local error message from the last failed C API call, or `NULL` if none.
 *
 * The returned pointer remains valid until the next `crust_*` call on the same thread.
 */
const char *crust_last_error(void);

/**
 * Frees a NUL-terminated string allocated by `crust_*` functions.
 */
void crust_string_free(char *s);

/**
 * Frees a [`CrustBytes`] buffer returned by serialization functions.
 */
void crust_bytes_free(struct CrustBytes buf);

/**
 * Detects CAD container format (`"DWG ..."`, `"DXF (ASCII) ..."`, or `"DXF (Binary) ..."`).
 * Caller must free the returned string via [`crust_string_free`].
 */
char *crust_detect_format(const uint8_t *data, uintptr_t len);

/**
 * Creates a new empty CAD document (`version_code` may be `NULL` for default `"AC1032"` / `R2018`).
 */
struct CrustDocument *crust_doc_new(const char *version_code);

/**
 * Frees a document allocated by `crust_doc_new`, `crust_doc_from_bytes`, or `crust_doc_from_file`.
 */
void crust_doc_free(struct CrustDocument *doc);

/**
 * Parses a DWG or DXF byte buffer into a [`CrustDocument`]. `password` may be `NULL`.
 */
struct CrustDocument *crust_doc_from_bytes(const uint8_t *data,
                                           uintptr_t len,
                                           const char *password);

/**
 * Reads a DWG or DXF file from disk. `password` may be `NULL`.
 */
struct CrustDocument *crust_doc_from_file(const char *path, const char *password);

/**
 * Serializes `doc` to bytes in `format` and `version_code` (`NULL` uses document version).
 */
struct CrustBytes crust_doc_to_bytes(const struct CrustDocument *doc,
                                     enum CrustFormat format,
                                     const char *version_code);

/**
 * Saves `doc` directly to `path`. Returns `0` on success, `-1` on failure.
 */
int crust_doc_save_file(const struct CrustDocument *doc,
                        const char *path,
                        enum CrustFormat format,
                        const char *version_code);

/**
 * Returns active format version code (`"AC1032"`, etc.). Free with [`crust_string_free`].
 */
char *crust_doc_version_code(const struct CrustDocument *doc);

/**
 * Returns total entity count across all blocks and spaces.
 */
uintptr_t crust_doc_entity_count(const struct CrustDocument *doc);

/**
 * Returns total layer count in the `LAYER` table.
 */
uintptr_t crust_doc_layer_count(const struct CrustDocument *doc);

/**
 * Ensures a layer exists with AutoCAD Color Index (`1..=255`). Returns `0` on success.
 */
int crust_doc_add_layer(struct CrustDocument *doc, const char *name, uint8_t aci);

/**
 * Adds a 3D line to `*Model_Space` on `layer` (`NULL` defaults to `"0"`). Returns `0` on success.
 */
int crust_doc_add_line(struct CrustDocument *doc,
                       double x1,
                       double y1,
                       double z1,
                       double x2,
                       double y2,
                       double z2,
                       const char *layer);

/**
 * Adds a circle to `*Model_Space` on `layer` (`NULL` defaults to `"0"`). Returns `0` on success.
 */
int crust_doc_add_circle(struct CrustDocument *doc,
                         double cx,
                         double cy,
                         double cz,
                         double radius,
                         const char *layer);

/**
 * Adds a `TEXT` entity to `*Model_Space` on `layer` (`NULL` defaults to `"0"`). Returns `0` on success.
 */
int crust_doc_add_text(struct CrustDocument *doc,
                       double x,
                       double y,
                       double z,
                       const char *text,
                       double height,
                       const char *layer);

/**
 * Adds a closed or open `LWPOLYLINE` from flat `[x0, y0, ...]` coordinates (`vertex_count` vertices).
 */
int crust_doc_add_lwpolyline(struct CrustDocument *doc,
                             const double *xy_flat,
                             uintptr_t vertex_count,
                             bool closed,
                             const char *layer);

/**
 * Translates all entities in `*Model_Space` by `(dx, dy, dz)`. Returns `0` on success.
 */
int crust_doc_translate_all(struct CrustDocument *doc, double dx, double dy, double dz);

/**
 * Removes unreferenced symbol table entries. Returns total removed entries, or `-1` on error.
 */
int crust_doc_purge(struct CrustDocument *doc);

/**
 * Audits (and optionally repairs) the database; returns JSON `AuditReport`. Free via [`crust_string_free`].
 */
char *crust_doc_audit_json(struct CrustDocument *doc,
                           bool repair);

/**
 * Returns JSON summary (version, counts, bounds). Free via [`crust_string_free`].
 */
char *crust_doc_summary_json(const struct CrustDocument *doc);

/**
 * Exports the drawing as standalone SVG XML. Free via [`crust_string_free`].
 */
char *crust_doc_to_svg(const struct CrustDocument *doc, bool light_bg, double width, double height);

/**
 * Exports the drawing as a GeoJSON FeatureCollection. Free via [`crust_string_free`].
 */
char *crust_doc_to_geojson(const struct CrustDocument *doc);

/**
 * Tessellates the drawing into paths + meshes (`curve_segments = 0` uses default 64) and returns JSON.
 * Free via [`crust_string_free`].
 */
char *crust_doc_tessellate_json(const struct CrustDocument *doc,
                                uintptr_t curve_segments);

/**
 * Lists available Model Space and Paper Space layouts as a JSON array.
 * Free via [`crust_string_free`].
 */
char *crust_doc_list_layouts_json(const struct CrustDocument *doc);

/**
 * Plots `doc` according to optional JSON options (`NULL` = A4 Model Space PDF)
 * and optional `.ctb`/`.stb` bytes (`ctb_data = NULL` / `ctb_len = 0` to omit).
 */
struct CrustBytes crust_doc_plot_with_ctb(const struct CrustDocument *doc,
                                          const char *options_json,
                                          const uint8_t *ctb_data,
                                          uintptr_t ctb_len);

/**
 * Plots `doc` according to optional JSON options (`NULL` = A4 Model Space PDF).
 */
struct CrustBytes crust_doc_plot(const struct CrustDocument *doc, const char *options_json);

#ifdef __cplusplus
}  // extern "C"
#endif  // __cplusplus

#endif  /* CRUST_FFI_H */
