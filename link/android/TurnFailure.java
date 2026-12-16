package icu.demacia1314.codex;

import org.json.JSONObject;

/** Translate Core's structured failure codes. Raw provider messages, response
 * bodies and details may contain private prompt text or authentication data. */
enum TurnFailure {
    AUTH, ACCESS, LIMIT, RATE, BUSY, MODEL, ENDPOINT, AUDIO, INPUT, LENGTH, PARTIAL, LINK, UNKNOWN;

    static TurnFailure classify(JSONObject error,boolean partial){
        Object info=error==null?null:error.opt("codexErrorInfo");
        String kind=info instanceof String?(String)info:"";
        if(info instanceof JSONObject){
            JSONObject variants=(JSONObject)info;
            for(String key:new String[]{"httpConnectionFailed","responseStreamConnectionFailed",
                "responseStreamDisconnected","responseTooManyFailedAttempts"}){
                JSONObject details=variants.optJSONObject(key);
                if(details==null)continue;
                kind=key;
                int status=details.optInt("httpStatusCode");
                if(status==401)return AUTH;
                if(status==402)return LIMIT;
                if(status==403)return ACCESS;
                if(status==404 || status==405)return ENDPOINT;
                if(status==429)return RATE;
                if(status==400 || status==422)return INPUT;
                if(status>=500 && status<=599)return BUSY;
                break;
            }
        }
        switch(kind){
            case "unauthorized":return AUTH;
            case "contextWindowExceeded":return LENGTH;
            case "sessionBudgetExceeded":case "usageLimitExceeded":case "apiKeySpendLimitExceeded":
            case "projectSpendLimitExceeded":case "organizationSpendLimitExceeded":return LIMIT;
            case "modelNotFound":return MODEL;
            case "rateLimitExceeded":return RATE;
            case "flexUnavailable":case "serverOverloaded":case "internalServerError":return BUSY;
            case "badRequest":return INPUT;
            case "responseStreamDisconnected":case "responseStreamConnectionFailed":
            case "responseTooManyFailedAttempts":case "httpConnectionFailed":
                return partial?PARTIAL:LINK;
            default:return partial?PARTIAL:UNKNOWN;
        }
    }
}
