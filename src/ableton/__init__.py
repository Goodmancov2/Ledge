# Lets Ledge hold clips and work the transport. Installed by Ledge: Settings > Connect to Ableton Live.
# It waits for Ledge to ask. The only things it changes are the buttons you press in Ledge's Live tab.
import json
import os
import socket

import Live
from _Framework.ControlSurface import ControlSurface

DOOR = os.path.expanduser("~/Library/Application Support/Ledge/live.sock")


def create_instance(c_instance):
    return Ledge(c_instance)


class Ledge(ControlSurface):

    def __init__(self, c_instance):
        ControlSurface.__init__(self, c_instance)
        self._door = None
        self._first = None
        try:
            os.makedirs(os.path.dirname(DOOR), exist_ok=True)
            if os.path.exists(DOOR):
                os.unlink(DOOR)
            door = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            door.bind(DOOR)
            os.chmod(DOOR, 0o600)
            door.listen(8)
            door.setblocking(False)
            self._door = door
        except OSError as e:
            self.log_message("Ledge can't be reached: %s" % e)

    def update_display(self):
        ControlSurface.update_display(self)
        if self._door is None:
            return
        # With several clips selected Live names none, so remember the one clicked first.
        self._first = self.song().view.detail_clip or self._first
        try:
            caller, _ = self._door.accept()
        except OSError:
            return
        try:
            caller.settimeout(0.2)
            words = caller.recv(64).decode("utf-8", "replace").split()
            if not words:  # Only looking whether anyone is here
                return
            caller.settimeout(1.0)
            try:
                if words[0] == "held":
                    answer = self._held()
                else:
                    self._do(*words)
                    answer = self._now()
            except Exception as e:
                answer = {"kind": "error", "why": str(e)}
            caller.sendall(json.dumps(answer).encode("utf-8"))
        except OSError:
            pass
        finally:
            caller.close()

    def _do(self, what, value=None):
        song = self.song()
        if what == "play":
            song.stop_playing() if song.is_playing else song.continue_playing()
        elif what == "start":
            song.current_song_time = 0
        elif what == "record":
            song.record_mode = not song.record_mode
        elif what == "loop":
            song.loop = not song.loop
        elif what == "metronome":
            song.metronome = not song.metronome
        elif what == "undo" and song.can_undo:
            song.undo()
        elif what == "redo" and song.can_redo:
            song.redo()
        elif what == "tempo":
            song.tempo = max(20.0, min(999.0, float(value)))

    def _now(self):
        song = self.song()
        at = song.get_current_beats_song_time()
        return {
            "playing": song.is_playing,
            "record": bool(song.record_mode),
            "loop": song.loop,
            "metronome": song.metronome,
            "undo": song.can_undo,
            "redo": song.can_redo,
            "tempo": round(song.tempo, 2),
            "at": "%d.%d.%d" % (at.bars, at.beats, at.sub_division),
        }

    def _held(self):
        song = self.song()
        clip = song.view.detail_clip
        if clip is not None:
            return {"kind": "clips", "clips": [self._whole(clip)]}
        if Live.Application.get_application().view.focused_document_view == "Session":
            clips = self._slots(song)
            return {"kind": "clips", "clips": [self._whole(c) for c in clips]} if clips else {"kind": "none"}
        clips = self._looped(song)
        return {"kind": "clips", "clips": clips} if clips else {"kind": "several"}

    def _slots(self, song):
        """Every clip between the one clicked first and the one clicked last."""
        last = song.view.highlighted_clip_slot
        if last is None:
            return []
        tracks = list(song.visible_tracks)

        def place(slot):
            track = slot.canonical_parent
            return tracks.index(track), list(track.clip_slots).index(slot)

        try:
            ends = [place(self._first.canonical_parent), place(last)]
        except Exception:  # The first one is gone, or sits in the Arrangement
            return [last.clip] if last.has_clip else []
        (t0, t1), (s0, s1) = (sorted(x) for x in zip(*ends))
        slots = [slot for track in tracks[t0:t1 + 1] for slot in list(track.clip_slots)[s0:s1 + 1]]
        return [slot.clip for slot in slots if slot.has_clip]

    def _looped(self, song):
        """The clips under the loop on the selected tracks. Live tells scripts no other stretch of time."""
        start, end = song.loop_start, song.loop_start + song.loop_length
        try:
            known = self._first.start_time < end and self._first.end_time > start
        except Exception:
            known = False
        if not song.loop or not known:
            return []
        found = []
        for track in song.tracks:
            if not track.is_part_of_selection or track.is_foldable:
                continue
            clips = [c for c in track.arrangement_clips if c.start_time < end and c.end_time > start]
            clips.sort(key=lambda c: c.start_time)
            found += [self._audio(c) for c in clips if c.is_audio_clip]
            clips = [c for c in clips if c.is_midi_clip]
            if not clips:
                continue
            notes = []
            for c in clips:
                skip = max(start - c.start_time, 0)
                for pitch, at, long, vel, off in self._played(c, min(end, c.end_time) - c.start_time):
                    if at >= skip:
                        notes.append([pitch, c.start_time - start + at, long, vel, off])
            name = self._name(clips[0])
            if len(clips) > 1:
                name += " and %d more" % (len(clips) - 1)
            found.append({"kind": "midi", "name": name, "beats": end - start, "notes": notes})
        return found

    def _name(self, clip):
        if clip.name:
            return clip.name
        up = clip.canonical_parent
        return getattr(up, "name", "") or getattr(up.canonical_parent, "name", "")

    def _audio(self, clip):
        return {"kind": "audio", "file": clip.file_path}

    def _whole(self, clip):
        if clip.is_audio_clip:
            return self._audio(clip)
        if clip.is_arrangement_clip:
            beats = clip.end_time - clip.start_time
            notes = self._played(clip, beats)
        else:
            # Once round the loop, with whatever leads into it.
            start = min(clip.start_marker, clip.loop_start) if clip.looping else clip.loop_start
            beats = clip.loop_end - start
            notes = self._notes(clip, start, beats)
        return {"kind": "midi", "name": self._name(clip), "beats": beats, "notes": notes}

    def _notes(self, clip, start, beats):
        notes = clip.get_notes_extended(from_pitch=0, pitch_span=128, from_time=start, time_span=beats)
        return [
            [n.pitch, n.start_time - start, min(n.duration, start + beats - n.start_time), n.velocity, n.release_velocity]
            for n in notes
            if not n.mute and n.start_time >= start
        ]

    def _played(self, clip, beats):
        """The notes as they sound over so many beats, with loops written out."""
        looping = clip.looping
        at = clip.start_marker if looping else clip.loop_start
        done, notes = 0.0, []
        for _ in range(4096):
            left = beats - done
            if left <= 0.0001:
                break
            span = min(left, clip.loop_end - at) if looping and at < clip.loop_end else left
            notes += [[p, done + s, d, v, r] for p, s, d, v, r in self._notes(clip, at, span)]
            done += span
            at = clip.loop_start
        return notes

    def disconnect(self):
        if self._door is not None:
            self._door.close()
            self._door = None
            try:
                os.unlink(DOOR)
            except OSError:
                pass
        ControlSurface.disconnect(self)
