-- One Finder event for the entire protected selection, in the user's session.
use framework "Foundation"
use scripting additions
on run argv
    set sources to {}
    repeat with sourcePath in argv
        set end of sources to POSIX file (contents of sourcePath)
    end repeat
    try
        with timeout of 3600 seconds
            tell application "Finder" to set trashedItems to delete sources
        end timeout
    on error number -128
        return "cancel"
    end try
    -- Privacy settings may hide the new URLs. Arke checks each source after this reply.
    if class of trashedItems is not list then set trashedItems to {trashedItems}
    set destinations to {}
    repeat with movedItem in trashedItems
        try
            set end of destinations to POSIX path of (movedItem as alias)
        on error
            set end of destinations to ""
        end try
    end repeat
    set dataOut to current application's NSJSONSerialization's dataWithJSONObject:destinations options:0 |error|:(missing value)
    return "ok" & ((current application's NSString's alloc()'s initWithData:dataOut encoding:4) as text)
end run
