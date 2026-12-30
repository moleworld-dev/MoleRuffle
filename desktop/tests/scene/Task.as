package com.mole.app.task {
    import flash.display.MovieClip;

    import flash.utils.ByteArray;

    public class Task extends MovieClip {
        private var _stepList:Array = [];
        private var runs:int = 0;
        private var offset:int = 0;

        public function Task() {
            var config:String = "<task><step id='1'/><step id='2'/></task>";
            var event:DownLoadEvent = new DownLoadEvent(config);
            onLoadXmlComplete(event);
            var first:TaskStep = _stepList[0];
            first.progress = 7;
            for (var n:int = 0; n < 12; n++) onLoadXmlComplete(event);
            trace("same=" + _stepList.length + " current=" + (first === _stepList[0]) +
                  " progress=" + _stepList[0].progress + " runs=" + runs);
            onLoadXmlComplete(new DownLoadEvent(config + " "));
            trace("changed=" + _stepList.length);
            _stepList = [];
            onLoadXmlComplete(event);
            offset = 1;
            onLoadXmlComplete(event);
            trace("different=" + _stepList.length);
            _stepList = [];
            offset = 0;
            onLoadXmlComplete(event);
            _stepList[0] = new TaskStep(this, 1, 0);
            onLoadXmlComplete(event);
            trace("replaced=" + _stepList.length);

            _stepList = [];
            var bytes:ByteArray = new ByteArray();
            bytes.writeUTFBytes(config);
            bytes.position = 1;
            onLoadXmlComplete(new DownLoadEvent(bytes));
            var copy:ByteArray = new ByteArray();
            copy.writeUTFBytes(config);
            copy.position = 2;
            onLoadXmlComplete(new DownLoadEvent(copy));
            trace("binary=" + _stepList.length + " positions=" + bytes.position + "," + copy.position);
            copy.position = copy.length;
            copy.writeUTFBytes(" ");
            onLoadXmlComplete(new DownLoadEvent(copy));
            trace("mutated=" + _stepList.length);
        }

        private function onLoadXmlComplete(e:DownLoadEvent):void {
            runs++;
            var xml:XML = new XML(e._data);
            for each (var node:XML in xml.step) {
                _stepList.push(new TaskStep(this, uint(node.@id), offset));
            }
        }
    }

    internal class DownLoadEvent {
        public var _data:*;
        public function DownLoadEvent(data:*) { _data = data; }
    }

    internal class TaskStep {
        public var _task:Task;
        public var _step:uint;
        public var _mapID:uint;
        public var _mapType:uint = 1;
        public var progress:int = 0;
        public function TaskStep(owner:Task, index:uint, map:uint) {
            _task = owner;
            _step = index;
            _mapID = map;
        }
    }
}
