"""Ergonomic Python bindings for the `crust` DWG and DXF library."""

from ._crust_py import CadDocument, detect_format

__all__ = ["CadDocument", "detect_format"]
