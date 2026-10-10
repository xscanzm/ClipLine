import sys
import winsound
from pathlib import Path
from typing import Optional
from PyQt6.QtCore import QUrl
from PyQt6.QtWidgets import QApplication

from .config import config, get_resource_path

class SoundPlayer:
    def __init__(self):
        self.tink_file = get_resource_path("sounds/tink.wav")
        self.pop_file = get_resource_path("sounds/pop.wav")
        self.trash_file = get_resource_path("sounds/trash.wav")

        self._tink_effect = None
        self._pop_effect = None
        self._trash_effect = None

    def _ensure_effects(self):
        if self._tink_effect is not None or QApplication.instance() is None:
            return
        try:
            from PyQt6.QtMultimedia import QSoundEffect

            def make_effect(path: Path, volume: float = 0.5):
                if not path.exists():
                    return None
                eff = QSoundEffect()
                eff.setSource(QUrl.fromLocalFile(str(path)))
                eff.setVolume(volume)
                return eff

            self._tink_effect = make_effect(self.tink_file, 0.5)
            self._pop_effect = make_effect(self.pop_file, 0.35)
            self._trash_effect = make_effect(self.trash_file, 0.6)
        except Exception:
            pass

    def play_tink(self):
        if not config.sound_on:
            return
        self._ensure_effects()
        try:
            if self._tink_effect and self._tink_effect.isLoaded():
                self._tink_effect.play()
            elif self.tink_file.exists():
                winsound.PlaySound(str(self.tink_file), winsound.SND_FILENAME | winsound.SND_ASYNC)
        except Exception:
            pass

    def play_pop(self):
        if not config.sound_on:
            return
        self._ensure_effects()
        try:
            if self._pop_effect and self._pop_effect.isLoaded():
                self._pop_effect.play()
            elif self.pop_file.exists():
                winsound.PlaySound(str(self.pop_file), winsound.SND_FILENAME | winsound.SND_ASYNC)
        except Exception:
            pass

    def play_trash(self):
        if not config.sound_on:
            return
        self._ensure_effects()
        try:
            if self._trash_effect and self._trash_effect.isLoaded():
                self._trash_effect.play()
            elif self.trash_file.exists():
                winsound.PlaySound(str(self.trash_file), winsound.SND_FILENAME | winsound.SND_ASYNC)
        except Exception:
            pass

sound_player = SoundPlayer()
