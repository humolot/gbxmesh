/* Proof that the C boundary works from C, and not only from a Rust test.
 *
 * Build and run:
 *   gcc -I crates/gbx-ffi/include crates/gbx-ffi/examples/demo.c \
 *       -L target/release -lgbxmesh_c -o out/tmp/demo
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "gbxmesh.h"

static const char *SOURCE =
    "part body\n"
    "  sphere r=0.5 seg=24 rings=14 color=#C06040\n"
    "part base\n"
    "  cylinder r=0.6 h=0.1 seg=24 color=#404048\n"
    "  move 0 -0.55 0\n"
    "model weld\n";

int main(void) {
    printf("gbxmesh %s\n", gbx_version());

    gbx_model *m = gbx_build(SOURCE);
    if (!m) {
        fprintf(stderr, "failed: %s\n", gbx_last_error());
        return 1;
    }
    printf("triangles: %llu\n", (unsigned long long)gbx_model_triangles(m));
    printf("vertices:   %llu\n", (unsigned long long)gbx_model_vertices(m));

    gbx_buffer *glb = gbx_model_export_glb(m);
    if (!glb) { fprintf(stderr, "glb: %s\n", gbx_last_error()); return 1; }
    printf("glb: %zu bytes, signature %.4s\n",
           gbx_buffer_len(glb), (const char *)gbx_buffer_data(glb));
    FILE *f = fopen("out/tmp/from_c.glb", "wb");
    if (f) { fwrite(gbx_buffer_data(glb), 1, gbx_buffer_len(glb), f); fclose(f); }
    gbx_buffer_free(glb);

    gbx_buffer *png = gbx_model_render_png(m, "3q", 256);
    if (!png) { fprintf(stderr, "png: %s\n", gbx_last_error()); return 1; }
    printf("png: %zu bytes\n", gbx_buffer_len(png));
    f = fopen("out/tmp/from_c.png", "wb");
    if (f) { fwrite(gbx_buffer_data(png), 1, gbx_buffer_len(png), f); fclose(f); }
    gbx_buffer_free(png);

    /* The error has to arrive readable on the other side. */
    gbx_model *bad = gbx_build("part x\n  no_such_thing\n");
    if (bad) { fprintf(stderr, "it should have failed\n"); return 1; }
    printf("expected error: %s\n", gbx_last_error());

    gbx_model_free(m);
    printf("ok\n");
    return 0;
}
