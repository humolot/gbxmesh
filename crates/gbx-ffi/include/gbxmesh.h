/* gbxmesh — the C surface.
 *
 * Three rules, and they hold for everything here:
 *
 *   1. Everything returned has EXACTLY one function that frees it. A model
 *      goes out through gbx_model_free; a buffer through gbx_buffer_free.
 *      Nothing here hands memory to your runtime's free().
 *   2. A panic does not cross: every function returns null or zero instead of
 *      unwinding the stack into your program.
 *   3. Whatever returns null writes the reason into gbx_last_error().
 *
 * The pointer from gbx_last_error is valid until the next call into the engine
 * ON THIS THREAD. Copy it before calling anything else.
 */
#ifndef GBXMESH_H
#define GBXMESH_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct GbxModel  gbx_model;
typedef struct GbxBuffer gbx_buffer;

/* The engine's version. Static; do not free. */
const char *gbx_version(void);

/* This thread's last error, or empty text. */
const char *gbx_last_error(void);

/* Reads and evaluates a .gbx source. Null on error. */
gbx_model *gbx_build(const char *source);
void       gbx_model_free(gbx_model *m);

uint64_t gbx_model_triangles(const gbx_model *m);
uint64_t gbx_model_vertices(const gbx_model *m);

/* Null-terminated JSON. Free with gbx_buffer_free. */
gbx_buffer *gbx_model_inspect(const gbx_model *m);

/* Binary GLB. Free with gbx_buffer_free. */
gbx_buffer *gbx_model_export_glb(const gbx_model *m);

/* PNG. `view` accepts front, back, left, right, top, 3q, game
 * or a "degrees,degrees" pair; null uses 3q. */
gbx_buffer *gbx_model_render_png(const gbx_model *m, const char *view, uint32_t size);

const uint8_t *gbx_buffer_data(const gbx_buffer *b);
size_t         gbx_buffer_len(const gbx_buffer *b);
void           gbx_buffer_free(gbx_buffer *b);

#ifdef __cplusplus
}
#endif
#endif /* GBXMESH_H */
