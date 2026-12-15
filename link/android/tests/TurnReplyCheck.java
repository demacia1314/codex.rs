package icu.demacia1314.codex;

public final class TurnReplyCheck {
    static void check(boolean ok) { if (!ok) throw new AssertionError(); }

    public static void main(String[] args) {
        TurnReply turn = new TurnReply(false);
        check(turn.notice("completed").isEmpty());
        turn.user();
        check(turn.notice("inProgress").isEmpty());
        check(turn.notice("completed").equals("missing"));
        turn.message("final_answer", "async", "Choose one");
        turn.message("commentary", "", "Checking");
        turn.message("final_answer", "", "  \n");
        check(turn.notice("completed").equals("missing"));
        turn.message("finalAnswer", "", "Done");
        check(turn.notice("completed").isEmpty());
        check(turn.notice("failed").equals("failed"));
        check(turn.notice("interrupted").equals("interrupted"));
        TurnReply legacy = new TurnReply(true);
        legacy.message("", "", "Ready");
        check(legacy.notice("completed").isEmpty());
        TurnReply progress = new TurnReply(false);
        progress.message("", "async", "Connecting");
        check(progress.notice("completed").equals("missing"));
        System.out.println("TurnReply checks passed");
    }
}
