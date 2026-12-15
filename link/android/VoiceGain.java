package icu.demacia1314.codex;

import java.util.Arrays;

/** Bounded 16 kHz mono PCM metering. One fixed gain per completed note. */
final class VoiceGain {
    private final int[] levels=new int[90*50+1];
    private int count, samples, high;

    void observe(byte[] data,int n) {
        for(int i=0;i<n;i+=2){
            high=Math.max(high,Math.abs((data[i]&255)|(data[i+1]<<8)));
            if(++samples==320)window();
        }
    }
    private void window(){
        if(high>=8 && count<levels.length)levels[count++]=high;
        samples=high=0;
    }
    int reference(){
        if(samples>0)window();
        if(count==0)return 0;
        Arrays.sort(levels,0,count);
        int peak=levels[count-1];
        if(count>=10){
            int sustained=levels[count-1-Math.max(1,count/20)];
            if(sustained>=16 && peak>5*sustained)return sustained;
        }
        return peak;
    }
    static void apply(byte[] data,int n,int peak) {
        if(peak<8 || peak>=26000)return;
        int target=Math.min(peak*512,26000);
        for(int i=0;i<n;i+=2){
            int value=((data[i]&255)|(data[i+1]<<8))*target/peak;
            if(Math.abs(value)>26000) value=Integer.signum(value)*(32000-36000000/(Math.abs(value)-20000));
            data[i]=(byte)value;
            data[i+1]=(byte)(value>>8);
        }
    }
}
