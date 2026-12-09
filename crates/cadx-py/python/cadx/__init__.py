"""Ergonomic Python bindings for the `cadx` DWG and DXF library."""

from ._cadx_py import CadDocument, detect_format

__all__ = ["CadDocument", "detect_format"]
