// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0
package dev.daybrite.day.location;

import android.content.Context;
import android.location.Address;
import android.location.Geocoder;
import android.os.Build;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;
import java.io.IOException;
import java.util.List;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

final class DayGeocoder {
    private DayGeocoder() {}
    private static final ExecutorService worker = Executors.newSingleThreadExecutor();
    static void lookup(Context context, long id, String query, double lat, double lon) {
        if (context == null || !Geocoder.isPresent()) {
            DayLocation.nativePlaces(id, 1, "");
            return;
        }
        Geocoder provider = new Geocoder(context);
        if (Build.VERSION.SDK_INT >= 33) {
            Geocoder.GeocodeListener listener = new Geocoder.GeocodeListener() {
                @Override public void onGeocode(List<Address> addresses) { deliver(id, addresses); }
                @Override public void onError(String message) { DayLocation.nativePlaces(id, 2, ""); }
            };
            try {
                if (query.isEmpty()) provider.getFromLocation(lat, lon, 8, listener);
                else provider.getFromLocationName(query, 8, listener);
            } catch (RuntimeException e) { DayLocation.nativePlaces(id, 2, ""); }
        } else {
            worker.execute(() -> legacyLookup(provider, id, query, lat, lon));
        }
    }
    @SuppressWarnings("deprecation") // Android 32 and earlier only have blocking methods.
    private static void legacyLookup(Geocoder provider, long id, String query, double lat, double lon) {
        try {
            deliver(id, query.isEmpty() ? provider.getFromLocation(lat, lon, 8)
                                        : provider.getFromLocationName(query, 8));
        } catch (IOException | RuntimeException e) { DayLocation.nativePlaces(id, 2, ""); }
    }
    private static void deliver(long id, List<Address> addresses) {
        JSONArray result = new JSONArray();
        try {
            if (addresses != null) for (Address a : addresses) {
                if (!a.hasLatitude() || !a.hasLongitude()) continue;
                JSONObject item = new JSONObject();
                item.put("latitude", a.getLatitude());
                item.put("longitude", a.getLongitude());
                item.put("name", a.getFeatureName());
                item.put("locality", a.getLocality());
                item.put("administrative_area", a.getAdminArea());
                item.put("country", a.getCountryName());
                item.put("country_code", a.getCountryCode());
                StringBuilder postal = new StringBuilder();
                for (int i = 0; i <= a.getMaxAddressLineIndex(); i++) {
                    String line = a.getAddressLine(i);
                    if (line == null || line.isEmpty()) continue;
                    if (postal.length() > 0) postal.append('\n');
                    postal.append(line);
                }
                if (postal.length() > 0) item.put("address", postal.toString());
                result.put(item);
            }
            DayLocation.nativePlaces(id, 0, result.toString());
        } catch (JSONException e) { DayLocation.nativePlaces(id, 2, ""); }
    }
}
