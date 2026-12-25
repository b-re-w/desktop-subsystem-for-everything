#!/bin/sh
# What Docker costs in a distribution, the same on DSL and on WSL 2: each line is what was measured,
# its value and its unit, with tabs between. docker.ps1 runs it in both and adds what only the host
# can measure. It needs Docker, and may ask its daemon.
#
#   docker.sh prepare            fetches the images, which nothing below waits for
#   docker.sh inside [folder]    measures; folder is one of the host's, as the distribution has it
#   docker.sh serve              starts the server the host asks
#   docker.sh three              starts three containers that wait
#   docker.sh clean              takes everything away again
set -eu
small=busybox:1.37
web=nginx:1.29-alpine
database=postgres:17-alpine

now() { date +%s%N; }
row() { printf '%s\t%s\t%s\n' "$1" "$2" "$3"; }
# timed <what> <command...>: how long the command takes, in ms.
timed() {
    what=$1
    shift
    begin=$(now)
    "$@" > /dev/null
    row "$what" $((($(now) - begin) / 1000000)) ms
}
# How long the middle one of five takes.
middle() {
    what=$1
    shift
    row "$what" "$(
        for turn in 1 2 3 4 5; do
            begin=$(now)
            "$@" > /dev/null
            echo $((($(now) - begin) / 1000000))
        done | sort -n | sed -n 3p
    )" ms
}
in_small() { docker run --rm "$@"; }

prepare() {
    for image in $small $web $database; do docker pull --quiet $image > /dev/null; done
}

# Many short programs, as a build with a configure script or a compiler has.
builds() {
    printf 'FROM %s\nRUN i=0; while [ $i -lt 1000 ]; do /bin/cat /etc/hostname > /dev/null; i=$((i+1)); done\n' \
        $small | docker build --no-cache --tag dsx-measure-build - 2> /dev/null
}

# 20000 files of 1 KiB in 200 folders, as `npm install` or `apt` leaves them.
small_files='mkdir /files && cd /files && x=$(head -c 768 /dev/urandom | base64 | tr -d "\n")
    for d in $(seq 200); do
        mkdir $d
        for f in $(seq 100); do echo "$x" > $d/$f; done
    done
    sync'

inside() {
    docker network create dsx-measure > /dev/null
    docker save $database --output /tmp/dsx-measure.tar

    timed 'docker run, the first' in_small $small /bin/true
    middle 'docker run' in_small $small /bin/true
    middle 'docker run, on the host network' in_small --network host $small /bin/true
    docker run --detach --name dsx-measure-waits $small sleep 1000 > /dev/null
    middle 'docker exec' docker exec dsx-measure-waits /bin/true
    timed '1000 programs in a container' docker exec dsx-measure-waits \
        sh -c 'i=0; while [ $i -lt 1000 ]; do /bin/cat /etc/hostname; i=$((i+1)); done'
    timed 'a build that starts 1000 programs' builds

    docker rmi --force $database > /dev/null
    timed 'putting an image of 100 MiB on the disk' docker load --quiet --input /tmp/dsx-measure.tar
    rm /tmp/dsx-measure.tar

    timed '20000 small files in a container' in_small $small sh -c "$small_files"
    timed '20000 small files in a volume' in_small --volume /files/files $small \
        sh -c "$(echo "$small_files" | sed 's,mkdir /files && cd /files,cd /files/files,')"

    docker run --detach --name dsx-measure-db --env POSTGRES_HOST_AUTH_METHOD=trust $database \
        > /dev/null
    # The server that prepares the files listens on its socket alone, and ends before the real one.
    until docker exec dsx-measure-db pg_isready --quiet --host 127.0.0.1; do sleep 0.2; done
    docker exec dsx-measure-db pgbench --username postgres --initialize --quiet --scale 5 \
        > /dev/null 2>&1
    for clients in 1 8; do
        row "database writes, $clients at a time" "$(docker exec dsx-measure-db pgbench \
            --username postgres --client $clients --jobs $clients --time 10 --no-vacuum 2> /dev/null |
            sed -n 's/^tps = \([0-9.]*\).*/\1/p')" /s
    done

    docker run --detach --name dsx-measure-peer --network dsx-measure $web > /dev/null
    docker exec dsx-measure-peer dd if=/dev/zero of=/usr/share/nginx/html/big bs=1M count=1024 \
        2> /dev/null
    begin=$(now)
    in_small --network dsx-measure $small wget -q -O /dev/null http://dsx-measure-peer/big
    row 'from container to container' $((1024 * 1000000000 / ($(now) - begin))) MiB/s

    sum='BEGIN { for (i = 0; i < 20000000; i++) x += i * i; print x }'
    timed 'one processor at work' in_small $small awk "$sum"
    timed 'every processor at work' in_small $small \
        sh -c "for i in \$(seq $(nproc)); do awk '$sum' & done; wait"

    if [ -n "${1-}" ]; then
        # 2000 files, read twice: the first time the host's cache may not have them.
        in_small --volume "$1:/host" $small sh -c 'mkdir -p /host/dsx-measure && cd /host/dsx-measure &&
            for f in $(seq 2000); do echo $f > $f; done'
        reads='cat /host/dsx-measure/* | wc -l'
        timed '2000 files of a folder of the host' in_small --volume "$1:/host" $small sh -c "$reads"
        timed 'the same again' in_small --volume "$1:/host" $small sh -c "$reads"
        rm -r "$1/dsx-measure"
    fi
    docker rm --force --volumes dsx-measure-waits dsx-measure-db dsx-measure-peer > /dev/null
}

serve() {
    docker run --detach --name dsx-measure-web --publish 3060:80 $web > /dev/null
    docker exec dsx-measure-web dd if=/dev/zero of=/usr/share/nginx/html/big bs=1M count=1024 \
        2> /dev/null
}

three() {
    docker rm --force dsx-measure-web > /dev/null
    docker run --detach --name dsx-measure-web $web > /dev/null
    docker run --detach --name dsx-measure-db --env POSTGRES_HOST_AUTH_METHOD=trust $database \
        > /dev/null
    docker run --detach --name dsx-measure-waits $small sleep 100000 > /dev/null
}

clean() {
    docker ps --all --quiet --filter name=dsx-measure |
        xargs --no-run-if-empty docker rm --force --volumes > /dev/null
    docker network rm dsx-measure > /dev/null 2>&1 || :
    docker rmi --force dsx-measure-build > /dev/null 2>&1 || :
}

"$@"
exit
