# cadx

Python bindings (`PyO3`) for reading, manipulating, auditing, tessellating, plotting, and writing AutoCAD **DWG** (`R13`–`R2018`) and **DXF** (`R12`–`R2018`, ASCII & Binary) drawings.

## Quick Start

```python
import json
from cadx import CadDocument, detect_format

doc = CadDocument("R2018")
doc.add_layer("FRAME", aci=2)
doc.add_line((0.0, 0.0, 0.0), (100.0, 0.0, 0.0), layer="FRAME")

dwg_bytes = doc.to_dwg("R2018")
print(detect_format(dwg_bytes))  # DWG R2018 (AC1032)

pdf_bytes = doc.plot(json.dumps({"format": "pdf", "paper": "A4", "plotStyle": "monochrome"}))
png_bytes = doc.plot(json.dumps({"format": "png", "dpi": 150}))
```
