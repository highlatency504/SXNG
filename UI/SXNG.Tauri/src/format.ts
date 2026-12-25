import { app } from "./store.svelte";
import type { Phase, Session } from "./types";

const DAY = 86_400_000;

export function phaseLabel(phase: Phase) {
  const t = app.t;
  return {
    running: t("En ejecución", "Running"),
    cancelling: t("Cancelando", "Cancelling"),
    completed: t("Finalizada", "Completed"),
    failed: t("Error", "Failed"),
    cancelled: t("Cancelada", "Cancelled"),
  }[phase];
}

export function sessionSeconds(session: Session) {
  const end = session.endedAt ? Date.parse(session.endedAt) : app.now;
  return Math.max(0, Math.floor((end - Date.parse(session.startedAt)) / 1000));
}

export function duration(seconds: number) {
  if (seconds < 60) return `${seconds} s`;
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes} min`;
  const rest = minutes % 60;
  return rest
    ? `${Math.floor(minutes / 60)} h ${rest} min`
    : `${Math.floor(minutes / 60)} h`;
}

export function compactDuration(seconds: number) {
  if (seconds < 3600) return duration(seconds);
  return `${(seconds / 3600).toLocaleString(app.preferences.Language, {
    maximumFractionDigits: 1,
  })} h`;
}

export function clock(seconds: number) {
  const part = (value: number) => String(value).padStart(2, "0");
  const hours = Math.floor(seconds / 3600);
  const rest = `${part(Math.floor(seconds / 60) % 60)}:${part(seconds % 60)}`;
  return hours ? `${hours}:${rest}` : rest;
}

export function startOfDay(time: number) {
  const date = new Date(time);
  date.setHours(0, 0, 0, 0);
  return date.getTime();
}

function daysAgo(value: string) {
  return Math.round(
    (startOfDay(app.now) - startOfDay(Date.parse(value))) / DAY,
  );
}

export function day(value: string) {
  const days = daysAgo(value);
  if (days === 0) return app.t("Hoy", "Today");
  if (days === 1) return app.t("Ayer", "Yesterday");
  const label = new Date(value).toLocaleDateString(app.preferences.Language, {
    weekday: days < 7 ? "long" : undefined,
    day: "numeric",
    month: "long",
    year: days > 300 ? "numeric" : undefined,
  });
  return label.charAt(0).toUpperCase() + label.slice(1);
}

export function shortDay(value: string) {
  return daysAgo(value) < 2
    ? day(value)
    : new Date(value).toLocaleDateString(app.preferences.Language, {
        day: "numeric",
        month: "short",
      });
}

export function relativeDay(value: string) {
  const days = daysAgo(value);
  if (days <= 0) return app.t("hoy", "today");
  if (days === 1) return app.t("ayer", "yesterday");
  if (days < 30) return app.t(`hace ${days} días`, `${days} days ago`);
  return new Date(value).toLocaleDateString(app.preferences.Language, {
    dateStyle: "medium",
  });
}

export function time(value: string) {
  return new Date(value).toLocaleTimeString(app.preferences.Language, {
    timeStyle: "short",
  });
}

export function date(value: string) {
  return new Date(value).toLocaleDateString(app.preferences.Language, {
    dateStyle: "long",
  });
}

export function bytes(value: number) {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let amount = value;
  let unit = 0;
  while (amount >= 1024 && unit < units.length - 1) {
    amount /= 1024;
    unit += 1;
  }
  return `${amount.toLocaleString(app.preferences.Language, {
    maximumFractionDigits: amount < 10 && unit > 0 ? 1 : 0,
  })} ${units[unit]}`;
}

export function week(sessions: Session[]) {
  const today = new Date(startOfDay(app.now));
  return Array.from({ length: 7 }, (_, index) => {
    const start = new Date(today);
    start.setDate(today.getDate() - 6 + index);
    const end = new Date(start);
    end.setDate(start.getDate() + 1);
    const entries = sessions.filter((session) => {
      const started = Date.parse(session.startedAt);
      return started >= start.getTime() && started < end.getTime();
    });
    return {
      label: start.toLocaleDateString(app.preferences.Language, {
        weekday: "short",
      }),
      today: index === 6,
      sessions: entries.length,
      seconds: entries.reduce(
        (total, session) => total + sessionSeconds(session),
        0,
      ),
    };
  });
}

export function initials(title: string) {
  const words = title.split(/[\s._-]+/).filter(Boolean);
  return (words.length > 1 ? words[0][0] + words[1][0] : title.slice(0, 2))
    .toLocaleUpperCase();
}

export function hue(id: string) {
  let value = 0;
  for (const character of id)
    value = (value * 31 + character.charCodeAt(0)) >>> 0;
  return value % 360;
}
