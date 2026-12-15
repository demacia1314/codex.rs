package icu.demacia1314.codex;

import java.nio.ByteBuffer;
import java.nio.ByteOrder;

public final class VoiceGainCheck {
    public static void main(String[] args){
        for(int[] example:new int[][]{{0,0},{5,5},{8,4096},{57,26000},{-57,-26000},{-32768,-32768},{31000,31000}}) {
            ByteBuffer bytes=ByteBuffer.allocate(32000).order(ByteOrder.LITTLE_ENDIAN);
            for(int i=0;i<16000;i++)bytes.putShort((short)example[0]);
            // Two extreme samples in a single frame exercise both polarities.
            if(Math.abs(example[0])==57)bytes.putShort(0,Short.MAX_VALUE).putShort(2,Short.MIN_VALUE);
            VoiceGain gain=new VoiceGain();
            gain.observe(bytes.array(),bytes.capacity());
            VoiceGain.apply(bytes.array(),bytes.capacity(),gain.reference());
            if(bytes.getShort(10)!=example[1])throw new AssertionError(example[0]);
            if(Math.abs(example[0])==57 && (bytes.getShort(0)<26000 || bytes.getShort(2)>-26000 ||
                bytes.getShort(0)>32000 || bytes.getShort(2)<-32000))throw new AssertionError("overflow");
        }
        System.out.println("PCM level and limiter checks passed");
    }
}
