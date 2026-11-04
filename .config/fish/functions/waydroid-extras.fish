function waydroid-extras --wraps waydroid-extras --description 'Run waydroid-extras using system Python'
    env PATH="/usr/bin:$PATH" /usr/bin/waydroid-extras $argv
end
