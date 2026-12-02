package org.moli.tv;
public final class CameraRoutesTest {
    static int checks;
    static void check(boolean value){checks++;if(!value)throw new AssertionError("check "+checks);}
    public static void main(String[] args) throws Exception {
        check(CameraRoutes.path("/camera-feed.json",null).equals("/cameras.json"));
        check(CameraRoutes.path("/camera-images/garden.jpg","revision=1234").equals("/images/garden.jpg?revision=1234"));
        for(String p:new String[]{"/camera-images/../a.jpg","/camera-images/%2e%2e.jpg","/camera-images/a/b.jpg","/camera-images/A.jpg","/camera-images/a.png"})check(CameraRoutes.path(p,"revision=1")==null);
        for(String q:new String[]{null,"","revision=0","revision=-1","revision=1&url=x","revision=1&revision=2","revision=%31"})check(CameraRoutes.path("/camera-images/a.jpg",q)==null);
        check(CameraRoutes.path("/camera-feed.json","x=1")==null);
        check(CameraRoutes.origin("http://192.0.2.2:8794","http://192.0.2.2:8790").equals("http://192.0.2.2:8794"));
        for(String origin:new String[]{"http://192.0.2.3:8794","http://u:p@192.0.2.2:8794","file:///a","http://192.0.2.2:8794/a","http://192.0.2.2:8794?x=y"}){
            try{CameraRoutes.origin(origin,"http://192.0.2.2:8790");throw new AssertionError("accepted unsafe origin");}catch(IllegalArgumentException expected){checks++;}
        }
        System.out.println(checks+" camera route checks passed");
    }
}
