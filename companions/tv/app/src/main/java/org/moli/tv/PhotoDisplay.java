package org.moli.tv;
import android.graphics.Bitmap;
import android.graphics.ImageDecoder;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.util.LinkedHashMap;

/** In-memory display copies, preserving originals and EXIF orientation. */
final class PhotoDisplay {
    private final LinkedHashMap<String,byte[]> cache=new LinkedHashMap<>(6,.75f,true);
    synchronized byte[] read(File file) throws Exception {
        String key=file.getName()+":"+file.lastModified()+":"+file.length();byte[] found=cache.get(key);if(found!=null)return found;
        Bitmap bitmap=ImageDecoder.decodeBitmap(ImageDecoder.createSource(file),(decoder,info,source)->{
            int w=info.getSize().getWidth(),h=info.getSize().getHeight();double scale=Math.min(1,2048.0/Math.max(w,h));
            decoder.setTargetSize(Math.max(1,(int)(w*scale)),Math.max(1,(int)(h*scale)));decoder.setAllocator(ImageDecoder.ALLOCATOR_SOFTWARE);
        });
        byte[] bytes;try(ByteArrayOutputStream out=new ByteArrayOutputStream()){bitmap.compress(Bitmap.CompressFormat.PNG,100,out);bytes=out.toByteArray();}finally{bitmap.recycle();}
        cache.put(key,bytes);long size=cache.values().stream().mapToLong(v->v.length).sum();while(cache.size()>6||size>12_000_000){String oldest=cache.keySet().iterator().next();size-=cache.remove(oldest).length;}
        return bytes;
    }
    synchronized void clear(){cache.clear();}
}
