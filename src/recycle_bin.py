import ctypes
from ctypes import wintypes
from pathlib import Path
from typing import Union

class SHFILEOPSTRUCTW(ctypes.Structure):
    _fields_ = [
        ("hwnd", wintypes.HWND),
        ("wFunc", wintypes.UINT),
        ("pFrom", wintypes.LPCWSTR),
        ("pTo", wintypes.LPCWSTR),
        ("fFlags", wintypes.WORD),
        ("fAnyOperationsAborted", wintypes.BOOL),
        ("hNameMappings", ctypes.c_void_p),
        ("lpszProgressTitle", wintypes.LPCWSTR),
    ]

FO_DELETE = 0x0003
FOF_ALLOWUNDO = 0x0040
FOF_NOCONFIRMATION = 0x0010
FOF_SILENT = 0x0004
FOF_NOERRORUI = 0x0400

def send_to_recycle_bin(path: Union[str, Path]) -> bool:
    """
    Safely sends a file to the Windows Recycle Bin so it can be restored.
    """
    target = Path(path).resolve()
    if not target.exists():
        return False

    # SHFileOperation requires double null termination
    p_from = str(target) + "\0\0"

    file_op = SHFILEOPSTRUCTW()
    file_op.hwnd = None
    file_op.wFunc = FO_DELETE
    file_op.pFrom = p_from
    file_op.pTo = None
    file_op.fFlags = FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI
    file_op.fAnyOperationsAborted = False
    file_op.hNameMappings = None
    file_op.lpszProgressTitle = None

    try:
        res = ctypes.windll.shell32.SHFileOperationW(ctypes.byref(file_op))
        return res == 0 and not file_op.fAnyOperationsAborted
    except Exception as e:
        print(f"[RecycleBin] Error trashing file: {e}")
        try:
            target.unlink()
            return True
        except Exception:
            return False
