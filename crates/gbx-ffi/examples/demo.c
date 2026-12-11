/* Prova de que a fronteira C funciona de C, e não só de um teste em Rust.
 *
 * Compilar e rodar:
 *   gcc -I crates/gbx-ffi/include crates/gbx-ffi/examples/demo.c \
 *       -L target/release -lgbxmesh_c -o out/tmp/demo
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "gbxmesh.h"

static const char *FONTE =
    "part corpo\n"
    "  sphere r=0.5 seg=24 rings=14 color=#C06040\n"
    "part base\n"
    "  cylinder r=0.6 h=0.1 seg=24 color=#404048\n"
    "  move 0 -0.55 0\n"
    "model weld\n";

int main(void) {
    printf("gbxmesh %s\n", gbx_version());

    gbx_model *m = gbx_build(FONTE);
    if (!m) {
        fprintf(stderr, "falhou: %s\n", gbx_last_error());
        return 1;
    }
    printf("triangulos: %llu\n", (unsigned long long)gbx_model_triangles(m));
    printf("vertices:   %llu\n", (unsigned long long)gbx_model_vertices(m));

    gbx_buffer *glb = gbx_model_export_glb(m);
    if (!glb) { fprintf(stderr, "glb: %s\n", gbx_last_error()); return 1; }
    printf("glb: %zu bytes, assinatura %.4s\n",
           gbx_buffer_len(glb), (const char *)gbx_buffer_data(glb));
    FILE *f = fopen("out/tmp/de_c.glb", "wb");
    if (f) { fwrite(gbx_buffer_data(glb), 1, gbx_buffer_len(glb), f); fclose(f); }
    gbx_buffer_free(glb);

    gbx_buffer *png = gbx_model_render_png(m, "3q", 256);
    if (!png) { fprintf(stderr, "png: %s\n", gbx_last_error()); return 1; }
    printf("png: %zu bytes\n", gbx_buffer_len(png));
    f = fopen("out/tmp/de_c.png", "wb");
    if (f) { fwrite(gbx_buffer_data(png), 1, gbx_buffer_len(png), f); fclose(f); }
    gbx_buffer_free(png);

    /* Erro tem de chegar legivel do outro lado. */
    gbx_model *ruim = gbx_build("part x\n  nao_existe_isso\n");
    if (ruim) { fprintf(stderr, "devia ter falhado\n"); return 1; }
    printf("erro esperado: %s\n", gbx_last_error());

    gbx_model_free(m);
    printf("ok\n");
    return 0;
}
