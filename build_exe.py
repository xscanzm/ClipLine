import os
import shutil
import subprocess
import sys
from pathlib import Path

def build():
    root = Path(__file__).resolve().parent
    dist_dir = root / "dist"
    build_dir = root / "build"
    icon_path = root / "resources" / "icon.ico"
    main_script = root / "main.py"

    print("=== Building ClipLine for Windows ===")

    for exe_name in ["ClipLine.exe", "Tendedero.exe"]:
        try:
            subprocess.run(["taskkill", "/f", "/im", exe_name], capture_output=True)
        except Exception:
            pass

    cmd = [
        sys.executable,
        "-m",
        "PyInstaller",
        "--noconsole",
        "--name=ClipLine",
        f"--icon={icon_path}",
        f"--add-data={root / 'resources'};resources",
        f"--add-data={root / 'src'};src",
        "--clean",
        "-y",
        str(main_script)
    ]

    print(f"Running command: {' '.join(cmd)}")
    subprocess.run(cmd, cwd=root, check=True)

    print("\n[Build Complete] Output in:")
    print(dist_dir / "ClipLine")

if __name__ == "__main__":
    build()
