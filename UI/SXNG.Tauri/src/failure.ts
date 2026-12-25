import type { Session } from "./types";

const DEADLINE = "guest process exceeded its execution deadline";

export function failure(session: Session) {
  if (!session.detail) return null;
  let message = session.detail;
  const report = /\{.*\}\s*$/s.exec(session.detail);
  if (report) {
    try {
      const value: unknown = JSON.parse(report[0]);
      if (
        value &&
        typeof value === "object" &&
        "message" in value &&
        typeof value.message === "string"
      )
        message = value.message;
    } catch {
      message = session.detail;
    }
  }
  return {
    deadline: message === DEADLINE,
    message: message.charAt(0).toUpperCase() + message.slice(1),
  };
}
