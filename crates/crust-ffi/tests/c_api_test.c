#include "../include/crust.h"

#include <assert.h>
#include <stdio.h>
#include <string.h>

int main(void) {
    CrustDocument* doc = crust_doc_new("R2018");
    assert(doc != NULL);

    char* ver = crust_doc_version_code(doc);
    assert(ver != NULL);
    assert(strcmp(ver, "AC1032") == 0);
    crust_string_free(ver);

    assert(crust_doc_add_layer(doc, "WALLS", 1) == 0);
    assert(crust_doc_add_line(doc, 0.0, 0.0, 0.0, 50.0, 0.0, 0.0, "WALLS") == 0);
    assert(crust_doc_add_circle(doc, 25.0, 15.0, 0.0, 8.0, "WALLS") == 0);
    assert(crust_doc_add_text(doc, 5.0, 5.0, 0.0, "C API Test", 2.5, "WALLS") == 0);

    const double poly_pts[8] = {0.0, 0.0, 10.0, 0.0, 10.0, 10.0, 0.0, 10.0};
    assert(crust_doc_add_lwpolyline(doc, poly_pts, 4, true, "WALLS") == 0);
    assert(crust_doc_entity_count(doc) == 4);
    assert(crust_doc_translate_all(doc, 5.0, 5.0, 0.0) == 0);

    CrustBytes dwg = crust_doc_to_bytes(doc, Dwg, "R2018");
    assert(dwg.data != NULL && dwg.len > 64);

    char* fmt = crust_detect_format(dwg.data, dwg.len);
    assert(fmt != NULL && strstr(fmt, "DWG R2018") != NULL);
    crust_string_free(fmt);

    CrustDocument* rt = crust_doc_from_bytes(dwg.data, dwg.len, NULL);
    assert(rt != NULL);
    assert(crust_doc_entity_count(rt) == 4);

    char* svg = crust_doc_to_svg(rt, true, 800.0, 600.0);
    assert(svg != NULL && strstr(svg, "<svg") != NULL);
    crust_string_free(svg);

    char* geo = crust_doc_to_geojson(rt);
    assert(geo != NULL && strstr(geo, "FeatureCollection") != NULL);
    crust_string_free(geo);

    char* audit = crust_doc_audit_json(rt, true);
    assert(audit != NULL && strstr(audit, "\"errors_found\":0") != NULL);
    crust_string_free(audit);

    crust_bytes_free(dwg);
    crust_doc_free(rt);
    crust_doc_free(doc);

    printf("C ABI FFI tests passed!\n");
    return 0;
}
