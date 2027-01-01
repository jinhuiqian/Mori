package dev.mori;
import android.app.Activity;import android.os.Bundle;import android.content.*;import android.net.Uri;import java.io.*;import java.util.*;
public class ShareFixtureActivity extends Activity {
 @Override public void onCreate(Bundle saved){super.onCreate(saved);try{
 String action=getIntent().getStringExtra("action");int count=getIntent().getIntExtra("count",1);File dir=new File(getCacheDir(),"transfer-tests");dir.mkdirs();ArrayList<Uri> uris=new ArrayList<>();
 for(int n=1;n<=count;n++){File f=new File(dir,"android-share-"+n+"-"+System.currentTimeMillis()+".bin");byte[] block=new byte[65536];for(int j=0;j<block.length;j++)block[j]=(byte)(j%251);try(FileOutputStream out=new FileOutputStream(f)){for(int k=0;k<128;k++)out.write(block);}uris.add(Uri.parse("content://dev.mori.test.files/"+f.getName()));}
 Intent send=new Intent(action).setComponent(new ComponentName("dev.mori","dev.mori.FileTransferActivity")).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
 ClipData clip=ClipData.newUri(getContentResolver(),"files",uris.get(0));for(int j=1;j<uris.size();j++)clip.addItem(new ClipData.Item(uris.get(j)));send.setClipData(clip);
 if(Intent.ACTION_VIEW.equals(action))send.setDataAndType(uris.get(0),"application/octet-stream");else{send.setType("application/octet-stream");if(count==1)send.putExtra(Intent.EXTRA_STREAM,uris.get(0));else send.putParcelableArrayListExtra(Intent.EXTRA_STREAM,uris);}
 startActivity(send);finish();}catch(Exception ex){throw new RuntimeException(ex);}}
}
