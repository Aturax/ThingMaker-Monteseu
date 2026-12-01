/**
 * The crew chime: two soft notes when a session comes to need you or
 * finishes its turn. Made with Web Audio, so there is no sound file to ship.
 * It keeps to the notification quiet hours, and to its own switch in
 * Settings › Notifications.
 */
import type { NotificationSettings } from "@thingmaker/contracts";
import { inQuietHours } from "./notifications";

/** Several sessions changing at once ring once, not in a burst. */
const SPACING_MS = 4000;

let context: AudioContext | null = null;
let lastRang = 0;

export function chimeAllowed(settings: Pick<NotificationSettings, "crewChime" | "quietHoursStart" | "quietHoursEnd"> | null, now: Date = new Date()): boolean {
  if (!settings || settings.crewChime === false) return false;
  return !inQuietHours(settings, now.getHours() * 60 + now.getMinutes());
}

/** Plays the chime when allowed and not just played. Returns whether it rang. */
export function chime(settings: Pick<NotificationSettings, "crewChime" | "quietHoursStart" | "quietHoursEnd"> | null): boolean {
  if (!chimeAllowed(settings)) return false;
  const now = Date.now();
  if (now - lastRang < SPACING_MS) return false;
  lastRang = now;
  try {
    const AudioContextClass = window.AudioContext ?? (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
    if (!AudioContextClass) return false;
    context ??= new AudioContextClass();
    const audio = context;
    if (audio.state === "suspended") void audio.resume();
    const start = audio.currentTime + 0.02;
    // A rising fifth, short and quiet.
    for (const [index, frequency] of [659.25, 987.77].entries()) {
      const oscillator = audio.createOscillator();
      const gain = audio.createGain();
      oscillator.type = "sine";
      oscillator.frequency.value = frequency;
      const at = start + index * 0.13;
      gain.gain.setValueAtTime(0, at);
      gain.gain.linearRampToValueAtTime(0.09, at + 0.015);
      gain.gain.exponentialRampToValueAtTime(0.0001, at + 0.45);
      oscillator.connect(gain).connect(audio.destination);
      oscillator.start(at);
      oscillator.stop(at + 0.5);
    }
    return true;
  } catch {
    return false;
  }
}
