let sharedCtx: AudioContext | null = null;

/**
 * Plays a soft, non-intrusive two-tone chime via Web Audio API without external audio assets.
 */
export function playNotificationSound(): void {
  try {
    const AudioCtx =
      window.AudioContext ||
      (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
    if (!AudioCtx) return;

    if (!sharedCtx) {
      sharedCtx = new AudioCtx();
    }
    if (sharedCtx.state === "suspended") {
      void sharedCtx.resume();
    }

    const now = sharedCtx.currentTime;
    const notes = [
      { freq: 659.25, start: 0, dur: 0.09 },
      { freq: 880.0, start: 0.08, dur: 0.14 },
    ];

    for (const n of notes) {
      const osc = sharedCtx.createOscillator();
      const gain = sharedCtx.createGain();
      osc.type = "sine";
      osc.frequency.setValueAtTime(n.freq, now + n.start);

      gain.gain.setValueAtTime(0.0001, now + n.start);
      gain.gain.exponentialRampToValueAtTime(0.06, now + n.start + 0.015);
      gain.gain.exponentialRampToValueAtTime(0.0001, now + n.start + n.dur);

      osc.connect(gain);
      gain.connect(sharedCtx.destination);
      osc.start(now + n.start);
      osc.stop(now + n.start + n.dur + 0.01);
    }
  } catch {
    // Ignore audio errors when WebView audio output is unavailable
  }
}
