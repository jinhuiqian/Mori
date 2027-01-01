package dev.mori;
import android.content.*;import android.database.*;import android.net.Uri;import android.os.ParcelFileDescriptor;import java.io.*;
public class ShareFixtureProvider extends ContentProvider {
 public boolean onCreate(){return true;}
 private File file(Uri uri)throws FileNotFoundException {String name=uri.getLastPathSegment();if(name==null||!name.matches("android-share-[0-9]+-[0-9]+\\.bin"))throw new FileNotFoundException();return new File(new File(getContext().getCacheDir(),"transfer-tests"),name);}
 public ParcelFileDescriptor openFile(Uri uri,String mode)throws FileNotFoundException{if(!mode.equals("r"))throw new FileNotFoundException();return ParcelFileDescriptor.open(file(uri),ParcelFileDescriptor.MODE_READ_ONLY);}
 public Cursor query(Uri uri,String[] columns,String selection,String[] args,String order){try{File f=file(uri);MatrixCursor c=new MatrixCursor(new String[]{"_display_name","_size"});c.addRow(new Object[]{f.getName(),f.length()});return c;}catch(Exception e){return null;}}
 public String getType(Uri uri){return "application/octet-stream";}
 public Uri insert(Uri uri,ContentValues values){throw new UnsupportedOperationException();}public int delete(Uri uri,String s,String[] args){throw new UnsupportedOperationException();}public int update(Uri uri,ContentValues values,String s,String[] args){throw new UnsupportedOperationException();}
}
