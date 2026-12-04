package org.moli.tv;

import java.net.URI;

/** Fixed read-only cache routes; never a camera URL or camera command. */
final class CameraRoutes {
    static String origin(String value, String moli) {
        try {
            URI u=URI.create(value), parent=URI.create(moli);
            if (!("http".equals(u.getScheme())||"https".equals(u.getScheme()))
                    || u.getHost()==null || !u.getHost().equalsIgnoreCase(parent.getHost())
                    || u.getUserInfo()!=null || u.getQuery()!=null || u.getFragment()!=null
                    || !u.getPath().isEmpty() || u.getPort()<1 || u.getPort()>65535)
                throw new IllegalArgumentException("Invalid camera cache origin");
            return value;
        } catch (RuntimeException e) { throw new IllegalArgumentException("Invalid camera cache origin"); }
    }
    static String path(String path,String query) {
        if ("/camera-feed.json".equals(path)) return query==null?"/cameras.json":null;
        if (path!=null && path.matches("/camera-images/[a-z][a-z0-9-]{0,23}\\.jpg")
                && query!=null && query.matches("revision=[1-9][0-9]{0,15}"))
            return path.replaceFirst("/camera-images/","/images/")+"?"+query;
        return null;
    }
}
