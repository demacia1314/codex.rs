package icu.demacia1314.codex;

/** Extra margin to keep the content rectangle entirely inside a corner arc. */
final class CurveInsets {
    private CurveInsets() {}
    static int clearance(int radius,int existing) {
        if (radius<=0 || existing>=radius) return 0;
        double offset=Math.min(radius/Math.sqrt(2.0),radius-(double)Math.max(0,existing));
        return (int)Math.ceil(radius-Math.sqrt((double)radius*radius-offset*offset));
    }
}
