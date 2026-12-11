/* gbxmesh — superfície C.
 *
 * Três regras, e elas valem para tudo aqui:
 *
 *   1. Toda coisa devolvida tem EXATAMENTE uma função que a libera.
 *      Modelo sai por gbx_model_free; buffer por gbx_buffer_free. Nada aqui
 *      devolve memória para o free() do seu runtime.
 *   2. Pânico não atravessa: toda função devolve nulo ou zero em vez de
 *      desenrolar a pilha para dentro do seu programa.
 *   3. Quem devolve nulo escreve o motivo em gbx_last_error().
 *
 * O ponteiro de gbx_last_error vale até a próxima chamada ao motor NESTA
 * thread. Copie antes de chamar outra coisa.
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

/* Versão do motor. Estática; não liberar. */
const char *gbx_version(void);

/* Último erro desta thread, ou texto vazio. */
const char *gbx_last_error(void);

/* Lê e avalia uma fonte .gbx. Nulo em erro. */
gbx_model *gbx_build(const char *source);
void       gbx_model_free(gbx_model *m);

uint64_t gbx_model_triangles(const gbx_model *m);
uint64_t gbx_model_vertices(const gbx_model *m);

/* JSON terminado em nulo. Liberar com gbx_buffer_free. */
gbx_buffer *gbx_model_inspect(const gbx_model *m);

/* GLB binário. Liberar com gbx_buffer_free. */
gbx_buffer *gbx_model_export_glb(const gbx_model *m);

/* PNG. `view` aceita front, back, left, right, top, 3q, game
 * ou um par "graus,graus"; nulo usa 3q. */
gbx_buffer *gbx_model_render_png(const gbx_model *m, const char *view, uint32_t size);

const uint8_t *gbx_buffer_data(const gbx_buffer *b);
size_t         gbx_buffer_len(const gbx_buffer *b);
void           gbx_buffer_free(gbx_buffer *b);

#ifdef __cplusplus
}
#endif
#endif /* GBXMESH_H */
