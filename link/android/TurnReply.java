package icu.demacia1314.codex;

/** Track visible replies separately from tool progress. Used for live turns
 * and restored history. A turn may contain several asynchronous questions. */
final class TurnReply {
    private boolean requested, answered, visible;
    boolean visible(){ return visible; }

    TurnReply(boolean requested) {
        this.requested = requested;
    }

    void user() { requested = true; }

    void message(String phase, String delivery, String text) {
        if (text.trim().isEmpty()) return;
        visible=true;
        if ("async".equals(delivery) || "commentary".equals(phase)) requested = true;
        else answered = true;  // Legacy engines can omit phase.
    }

    String notice(String status) {
        if ("interrupted".equals(status) || "failed".equals(status)) return status;
        return requested && !answered && "completed".equals(status) ? "missing" : "";
    }
}
