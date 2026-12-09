#ifndef CADX_FFI_H
#define CADX_FFI_H

#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>

/**
 * Output format selector for C FFI export functions.
 */
typedef enum CadxFormat {
    Dwg = 0,
    DxfAscii = 1,
    DxfBinary = 2,
} CadxFormat;

/**
 * Opaque CAD document handle managed by `cadx_doc_new` / `cadx_doc_free`.
 */
typedef struct CadxDocument CadxDocument;

/**
 * Heap-allocated byte buffer returned by serialization APIs; release with [`cadx_bytes_free`].
 */
typedef struct CadxBytes {
    uint8_t *data;
    uintptr_t len;
    uintptr_t cap;
} CadxBytes;

#ifdef __cplusplus
extern "C" {
#endif // __cplusplus

/**
 * Returns the thread-local error message from the last failed C API call, or `NULL` if none.
 *
 * The returned pointer remains valid until the next `cadx_*` call on the same thread.
 */
const char *cadx_last_error(void);

/**
 * Frees a NUL-terminated string allocated by `cadx_*` functions.
 */
void cadx_string_free(char *s);

/**
 * Frees a [`CadxBytes`] buffer returned by serialization functions.
 */
void cadx_bytes_free(struct CadxBytes buf);

/**
 * Detects CAD container format (`"DWG ..."`, `"DXF (ASCII) ..."`, or `"DXF (Binary) ..."`).
 * Caller must free the returned string via [`cadx_string_free`].
 */
char *cadx_detect_format(const uint8_t *data, uintptr_t len);

/**
 * Creates a new empty CAD document (`version_code` may be `NULL` for default `"AC1032"` / `R2018`).
 */
struct CadxDocument *cadx_doc_new(const char *version_code);

/**
 * Frees a document allocated by `cadx_doc_new`, `cadx_doc_from_bytes`, or `cadx_doc_from_file`.
 */
void cadx_doc_free(struct CadxDocument *doc);

/**
 * Parses a DWG or DXF byte buffer into a [`CadxDocument`]. `password` may be `NULL`.
 */
struct CadxDocument *cadx_doc_from_bytes(const uint8_t *data, uintptr_t len, const char *password);

/**
 * Reads a DWG or DXF file from disk. `password` may be `NULL`.
 */
struct CadxDocument *cadx_doc_from_file(const char *path, const char *password);

/**
 * Serializes `doc` to bytes in `format` and `version_code` (`NULL` uses document version).
 */
struct CadxBytes cadx_doc_to_bytes(const struct CadxDocument *doc,
                                   enum CadxFormat format,
                                   const char *version_code);

/**
 * Saves `doc` directly to `path`. Returns `0` on success, `-1` on failure.
 */
int cadx_doc_save_file(const struct CadxDocument *doc,
                       const char *path,
                       enum CadxFormat format,
                       const char *version_code);

/**
 * Returns active format version code (`"AC1032"`, etc.). Free with [`cadx_string_free`].
 */
char *cadx_doc_version_code(const struct CadxDocument *doc);

/**
 * Returns total entity count across all blocks and spaces.
 */
uintptr_t cadx_doc_entity_count(const struct CadxDocument *doc);

/**
 * Returns total layer count in the `LAYER` table.
 */
uintptr_t cadx_doc_layer_count(const struct CadxDocument *doc);

/**
 * Ensures a layer exists with AutoCAD Color Index (`1..=255`). Returns `0` on success.
 */
int cadx_doc_add_layer(struct CadxDocument *doc, const char *name, uint8_t aci);

/**
 * Adds a 3D line to `*Model_Space` on `layer` (`NULL` defaults to `"0"`). Returns `0` on success.
 */
int cadx_doc_add_line(struct CadxDocument *doc,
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
int cadx_doc_add_circle(struct CadxDocument *doc,
                        double cx,
                        double cy,
                        double cz,
                        double radius,
                        const char *layer);

/**
 * Adds a `TEXT` entity to `*Model_Space` on `layer` (`NULL` defaults to `"0"`). Returns `0` on success.
 */
int cadx_doc_add_text(struct CadxDocument *doc,
                      double x,
                      double y,
                      double z,
                      const char *text,
                      double height,
                      const char *layer);

/**
 * Adds a closed or open `LWPOLYLINE` from flat `[x0, y0, ...]` coordinates (`vertex_count` vertices).
 */
int cadx_doc_add_lwpolyline(struct CadxDocument *doc,
                            const double *xy_flat,
                            uintptr_t vertex_count,
                            bool closed,
                            const char *layer);

/**
 * Translates all entities in `*Model_Space` by `(dx, dy, dz)`. Returns `0` on success.
 */
int cadx_doc_translate_all(struct CadxDocument *doc, double dx, double dy, double dz);

/**
 * Removes unreferenced symbol table entries. Returns total removed entries, or `-1` on error.
 */
int cadx_doc_purge(struct CadxDocument *doc);

/**
 * Audits (and optionally repairs) the database; returns JSON `AuditReport`. Free via [`cadx_string_free`].
 */
char *cadx_doc_audit_json(struct CadxDocument *doc,
                          bool repair);

/**
 * Returns JSON summary (version, counts, bounds). Free via [`cadx_string_free`].
 */
char *cadx_doc_summary_json(const struct CadxDocument *doc);

/**
 * Exports the drawing as standalone SVG XML. Free via [`cadx_string_free`].
 */
char *cadx_doc_to_svg(const struct CadxDocument *doc, bool light_bg, double width, double height);

/**
 * Exports the drawing as a GeoJSON FeatureCollection. Free via [`cadx_string_free`].
 */
char *cadx_doc_to_geojson(const struct CadxDocument *doc);

/**
 * Tessellates the drawing into paths + meshes (`curve_segments = 0` uses default 64) and returns JSON.
 * Free via [`cadx_string_free`].
 */
char *cadx_doc_tessellate_json(const struct CadxDocument *doc,
                               uintptr_t curve_segments);

/**
 * Lists available Model Space and Paper Space layouts as a JSON array.
 * Free via [`cadx_string_free`].
 */
char *cadx_doc_list_layouts_json(const struct CadxDocument *doc);

/**
 * Plots `doc` according to optional JSON options (`NULL` = A4 Model Space PDF)
 * and optional `.ctb`/`.stb` bytes (`ctb_data = NULL` / `ctb_len = 0` to omit).
 */
struct CadxBytes cadx_doc_plot_with_ctb(const struct CadxDocument *doc,
                                        const char *options_json,
                                        const uint8_t *ctb_data,
                                        uintptr_t ctb_len);

/**
 * Plots `doc` according to optional JSON options (`NULL` = A4 Model Space PDF).
 */
struct CadxBytes cadx_doc_plot(const struct CadxDocument *doc, const char *options_json);

#ifdef __cplusplus
}  // extern "C"
#endif  // __cplusplus

#endif  /* CADX_FFI_H */
