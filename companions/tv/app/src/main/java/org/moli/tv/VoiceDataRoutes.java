package org.moli.tv;

import java.util.regex.Matcher;
import java.util.regex.Pattern;

/** Fixed read-only weather tile route; no arbitrary upstream URL or query. */
final class VoiceDataRoutes {
    private static final Pattern TILE=Pattern.compile("/api/weather/land/([0-9]{1,2})/([0-9]{1,6})/([0-9]{1,6})\\.png");
    static boolean landTile(String path) {
        Matcher match=TILE.matcher(path);
        if(!match.matches())return false;
        int z=Integer.parseInt(match.group(1)),x=Integer.parseInt(match.group(2)),y=Integer.parseInt(match.group(3));
        return z<=18&&x<(1<<z)&&y<(1<<z);
    }
}
