-- Run just this Foundation call with authorization. Never load code from the app
-- bundle or a temporary file as root. Neither operation overwrites a destination.
use framework "Foundation"
on run argv
    set {verb, sourcePath, targetPath} to argv
    set fm to current application's NSFileManager's defaultManager()
    if verb is "copy" then
        set {success, failure} to fm's copyItemAtPath:sourcePath toPath:targetPath |error|:(reference)
    else if verb is "move" then
        set {success, failure} to fm's moveItemAtPath:sourcePath toPath:targetPath |error|:(reference)
    else
        error "Unsupported operation"
    end if
    if not success then error (failure's localizedDescription() as text)
    return "ok"
end run
