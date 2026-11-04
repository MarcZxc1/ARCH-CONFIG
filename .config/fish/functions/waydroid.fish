function waydroid --wraps waydroid --description 'Run waydroid using system Python'
    env PATH="/usr/bin:$PATH" /usr/bin/waydroid $argv
end
